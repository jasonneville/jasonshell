// SEC-14 RED contract: the snip Escape low-level keyboard hook is scoped to a snip, not to the process.
// Include at runtime_acceptance module scope (see snipping_runtime_acceptance.rs). Uses the production
// SnipRuntime/Coordinator/EventRouter and a fake hook API on the real listener thread; one test also
// exercises the real SetWindowsHookExW/UnhookWindowsHookEx pair in-process (no input injection).
//
// Production seams assumed by these tests (crate::snipping::escape):
//   pub(crate) trait HookApi: Send + 'static {
//       /// Called ONLY on the listener thread. Err(code) = install failure.
//       fn install(&mut self) -> Result<isize, u32>;
//       /// Called ONLY on the listener thread, with a handle previously returned by `install`.
//       fn uninstall(&mut self, handle: isize);
//   }
//   pub(crate) fn install_with(runtime: Weak<SnipRuntime>, api: Box<dyn HookApi>)
//       -> Result<Arc<EventRouter>, SnipError>;   // `install(runtime)` = install_with(runtime, Win32 api)
//       // install_with/install must succeed WITHOUT installing a hook (hook failure is no longer a startup error)
//   impl EventRouter {
//       pub(crate) fn hook_installed(&self) -> bool;                       // listener holds a live hook handle
//       pub(crate) fn acquire_hook(&self, generation: u64) -> Result<(), SnipError>; // synchronous: installed on Ok
//       pub(crate) fn release_hook(&self, generation: u64);                // generation-owned; stale = no-op
//   }
// SnipRuntime (same module tree) must call acquire_hook before coordinator.start publishes anything visible
// and release it once no Preparing/Selecting generation remains. Release may be asynchronous (<= ~100 ms).
mod hook_scope {
    use super::*;
    use crate::snipping::escape::{install_with, HookApi};
    use std::thread::ThreadId;

    #[derive(Default)]
    struct HookLog {
        installs: usize,
        uninstalls: usize,
        live: Vec<isize>,
        next: isize,
        /// Remaining install calls that must fail (usize::MAX = always).
        fail_installs: usize,
        violations: Vec<String>,
        threads: Vec<ThreadId>,
        /// When set and closed, `install` blocks (on the listener thread) until the gate opens.
        gate: Option<Arc<Gate>>,
    }
    struct Gate(Mutex<bool>, std::sync::Condvar);
    impl Gate {
        fn closed() -> Arc<Self> {
            Arc::new(Self(Mutex::new(false), std::sync::Condvar::new()))
        }
        fn open(&self) {
            *self.0.lock().unwrap() = true;
            self.1.notify_all();
        }
        fn wait(&self) {
            let mut open = self.0.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !*open && Instant::now() < deadline {
                open = self.1.wait_timeout(open, Duration::from_millis(50)).unwrap().0;
            }
        }
    }
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<HookLog>>);
    struct FakeHook(Log);
    impl HookApi for FakeHook {
        fn install(&mut self) -> Result<isize, u32> {
            let gate = (self.0).0.lock().unwrap().gate.clone();
            if let Some(gate) = gate {
                gate.wait();
            }
            let mut log = (self.0).0.lock().unwrap();
            log.threads.push(thread::current().id());
            if log.fail_installs > 0 {
                if log.fail_installs != usize::MAX {
                    log.fail_installs -= 1;
                }
                return Err(1428);
            }
            log.installs += 1;
            if !log.live.is_empty() {
                log.violations.push("install while a hook is already live".into());
            }
            log.next += 1;
            let handle = log.next;
            log.live.push(handle);
            Ok(handle)
        }
        fn uninstall(&mut self, handle: isize) {
            let mut log = (self.0).0.lock().unwrap();
            log.threads.push(thread::current().id());
            log.uninstalls += 1;
            match log.live.iter().position(|h| *h == handle) {
                Some(index) => {
                    log.live.remove(index);
                }
                None => log.violations.push(format!("uninstall of non-live handle {handle}")),
            }
        }
    }
    impl Log {
        fn live(&self) -> usize {
            self.0.lock().unwrap().live.len()
        }
        fn installs(&self) -> usize {
            self.0.lock().unwrap().installs
        }
        fn uninstalls(&self) -> usize {
            self.0.lock().unwrap().uninstalls
        }
        fn fail(&self, count: usize) {
            self.0.lock().unwrap().fail_installs = count;
        }
        fn violations(&self) -> Vec<String> {
            self.0.lock().unwrap().violations.clone()
        }
    }
    fn attach(f: &Fixture) -> (Arc<crate::snipping::escape::EventRouter>, Log) {
        let log = Log::default();
        let router = install_with(Arc::downgrade(&f.runtime), Box::new(FakeHook(log.clone())))
            .expect("runtime escape install must not depend on hook registration");
        *f.runtime.escape.lock().unwrap() = Some(router.clone());
        (router, log)
    }
    fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn settle_released(router: &crate::snipping::escape::EventRouter, log: &Log) {
        wait_until("hook released when no snip generation is active", || {
            log.live() == 0 && !router.hook_installed()
        });
    }
    fn cancel_selecting(f: &Fixture, t: &Token) {
        escape_overlay(f, t);
        assert_eq!(f.runtime.coordinator.inspect().phase, Some(Phase::Selecting));
        assert!(f.runtime.native_escape(t, true));
    }

    #[test]
    fn sec14_hook_is_not_installed_by_runtime_startup() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        assert!(!router.hook_installed(), "no LL hook before any snip");
        assert_eq!((log.installs(), log.live()), (0, 0));
        router.stop_and_drain().unwrap();
        assert_eq!((log.installs(), log.uninstalls()), (0, 0), "an idle listener never touches the hook");
        assert!(log.violations().is_empty());
    }

    #[test]
    fn sec14_hook_install_failure_does_not_fail_runtime_installation() {
        let f = Fixture::new();
        let log = Log::default();
        log.fail(usize::MAX);
        let router = install_with(Arc::downgrade(&f.runtime), Box::new(FakeHook(log.clone())));
        assert!(router.is_ok(), "startup must succeed even when SetWindowsHookExW would fail: {:?}", router.as_ref().err());
        router.unwrap().stop_and_drain().unwrap();
    }

    #[test]
    fn sec14_hook_is_live_from_preparation_through_selecting_and_gone_after_cancel() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        let work = f.launch();
        let t = f.pending();
        // Preparing: overlays are not visible yet, but Escape must already be observable (pin-for-show guarantee).
        assert_eq!(f.runtime.coordinator.inspect().phase, Some(Phase::Preparing));
        assert!(router.hook_installed() && log.live() == 1, "hook must be installed synchronously before overlays can show");
        v::ack(&f.runtime, bar(), t.clone()).unwrap();
        assert_eq!(work.finish(), Ok(t.clone()));
        assert!(router.hook_installed() && log.live() == 1, "hook stays installed while Selecting");
        cancel_selecting(&f, &t);
        settle_released(&router, &log);
        assert_eq!((log.installs(), log.uninstalls()), (1, 1));
        f.clean();
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_hook_is_released_when_preview_is_reached_and_reinstalled_for_a_replacement() {
        let f = Fixture::with_clipboard(Arc::new(EscapeClipboard(Arc::new(Mutex::new(Vec::new())))));
        let (router, log) = attach(&f);
        let t = f.accepted();
        let overlay = escape_overlay(&f, &t);
        assert_eq!(log.live(), 1);
        f.runtime.coordinator.begin_selection(overlay.clone(), t.clone(), "m0".into()).unwrap();
        f.runtime
            .coordinator
            .complete(overlay, t.clone(), "m0".into(), crate::snipping::geometry::LogicalRect { x: 0.0, y: 0.0, width: 2.0, height: 2.0 })
            .unwrap();
        assert_eq!(f.runtime.coordinator.inspect().phase, Some(Phase::Preview));
        settle_released(&router, &log);
        // Replacement snip over a retained Preview installs again, and cancelling back to Preview releases again.
        let replacement = f.accepted();
        assert!(router.hook_installed() && log.live() == 1);
        cancel_selecting(&f, &replacement);
        assert_eq!(f.runtime.coordinator.inspect().phase, Some(Phase::Preview));
        settle_released(&router, &log);
        assert_eq!((log.installs(), log.uninstalls()), (2, 2));
        let preview = f.windows.live.lock().unwrap().values().next().unwrap().caller.clone();
        f.runtime.coordinator.dismiss(preview, t).unwrap();
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_hook_is_released_after_preparation_timeout_and_capture_failure() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        let work = f.launch();
        let _t = f.pending();
        assert_eq!(log.live(), 1);
        f.expire();
        assert_eq!(work.finish(), Err(SnipError::ReadinessTimeout));
        settle_released(&router, &log);
        f.clean();

        *f.capture_fail.lock().unwrap() = true;
        let work = f.launch();
        let t = f.pending();
        assert_eq!(log.live(), 1);
        v::ack(&f.runtime, bar(), t).unwrap();
        assert_eq!(work.finish(), Err(SnipError::CaptureFailed));
        settle_released(&router, &log);
        f.clean();
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_hook_install_failure_at_snip_start_fails_cleanly_and_a_retry_succeeds() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        log.fail(1);
        let result = f.launch().finish();
        assert_eq!(result, Err(SnipError::Inactive), "sanitized start error, not a panic or raw OS code");
        assert!(f.prepared.try_recv().is_err(), "no prepare event may be emitted once the hook cannot be installed");
        assert!(f.windows.live.lock().unwrap().is_empty(), "no overlays left");
        assert_eq!(f.count("show"), 0);
        assert_eq!(f.count("capture"), 0);
        assert!(v::pending(&f.runtime).is_none());
        assert!(!router.hook_installed() && log.live() == 0);
        f.clean();
        // The failure is not latched: the next start installs and works.
        let t = f.accepted();
        assert!(router.hook_installed());
        cancel_selecting(&f, &t);
        settle_released(&router, &log);
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_hook_is_released_on_runtime_shutdown_and_drain() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        let t = f.accepted();
        escape_overlay(&f, &t);
        assert_eq!(log.live(), 1);
        f.runtime.shutdown();
        settle_released(&router, &log);

        let f = Fixture::new();
        let (router, log) = attach(&f);
        let _t = f.accepted();
        assert_eq!(log.live(), 1);
        router.stop_and_drain().unwrap();
        assert_eq!((log.live(), log.installs(), log.uninstalls()), (0, 1, 1), "drain joins the listener: no leaked hook");
        assert!(!router.hook_installed());
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_hook_calls_happen_only_on_one_dedicated_listener_thread() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        let t = f.accepted();
        cancel_selecting(&f, &t);
        settle_released(&router, &log);
        router.stop_and_drain().unwrap();
        let threads = log.0.lock().unwrap().threads.clone();
        assert!(threads.len() >= 2, "install and uninstall were both observed");
        assert!(threads.iter().all(|id| *id == threads[0]), "an LL hook must be created and removed on its message-pump thread");
        assert_ne!(threads[0], thread::current().id());
    }

    #[test]
    fn sec14_back_to_back_snips_never_lose_or_leak_the_hook() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        for round in 0..20 {
            // Cancel immediately followed by a new start: the previous generation's release may still be in
            // flight when the next acquire happens and must never remove the newer generation's hook.
            let t = f.accepted();
            assert!(router.hook_installed() && log.live() == 1, "round {round}: hook live for the new generation");
            cancel_selecting(&f, &t);
        }
        let last = f.accepted();
        // Allow any in-flight stale release from earlier generations to run, then re-assert it did no harm.
        thread::sleep(Duration::from_millis(150));
        assert!(router.hook_installed() && log.live() == 1, "stale release removed a newer generation's hook");
        cancel_selecting(&f, &last);
        settle_released(&router, &log);
        assert_eq!(log.installs(), log.uninstalls());
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_stale_generation_release_cannot_remove_a_newer_generations_hook() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        router.acquire_hook(1).unwrap();
        assert!(router.hook_installed());
        router.acquire_hook(2).unwrap();
        router.release_hook(1);
        thread::sleep(Duration::from_millis(150));
        assert!(router.hook_installed() && log.live() == 1, "release(1) after acquire(2) must be a no-op for the hook");
        router.release_hook(1);
        router.release_hook(7);
        thread::sleep(Duration::from_millis(60));
        assert!(router.hook_installed(), "duplicate or unknown generations never uninstall");
        router.release_hook(2);
        settle_released(&router, &log);
        router.acquire_hook(3).unwrap();
        assert!(router.hook_installed() && log.live() == 1, "reinstall after full release");
        router.release_hook(3);
        settle_released(&router, &log);
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_acquire_reports_install_failure_without_leaving_state_behind() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        log.fail(1);
        assert!(router.acquire_hook(1).is_err());
        assert!(!router.hook_installed() && log.live() == 0);
        router.release_hook(1); // must be harmless
        router.acquire_hook(2).unwrap();
        assert!(router.hook_installed());
        router.release_hook(2);
        settle_released(&router, &log);
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_real_win32_hook_is_installed_only_while_acquired() {
        let f = Fixture::new();
        let router = crate::snipping::escape::install(Arc::downgrade(&f.runtime)).expect("production listener");
        assert!(!router.hook_installed(), "production listener must start without a system-wide hook");
        router.acquire_hook(1).expect("real SetWindowsHookExW");
        assert!(router.hook_installed());
        router.release_hook(1);
        wait_until("real hook released", || !router.hook_installed());
        router.stop_and_drain().unwrap();
        assert!(!router.hook_installed());
    }

    /// Lost-wakeup stress: commands racing the listener's drain-then-sleep window must never be stranded.
    #[test]
    fn sec14_concurrent_acquire_release_never_strands_a_command_and_shutdown_stays_prompt() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        let slowest = Arc::new(Mutex::new(Duration::ZERO));
        let workers: Vec<_> = (0..4u64)
            .map(|worker| {
                let router = router.clone();
                let slowest = slowest.clone();
                thread::spawn(move || {
                    for round in 0..300u64 {
                        let generation = worker * 1_000_000 + round + 1;
                        let started = Instant::now();
                        let result = router.acquire_hook(generation);
                        let took = started.elapsed();
                        assert!(result.is_ok(), "worker {worker} round {round}: acquire failed after {took:?}: {result:?}");
                        assert!(took < Duration::from_millis(1900), "acquire took {took:?}, near the 2 s bound");
                        {
                            let mut max = slowest.lock().unwrap();
                            *max = (*max).max(took);
                        }
                        // Vary the gap so some releases land while the listener is between drain and sleep.
                        if round % 3 == 0 {
                            thread::yield_now();
                        }
                        router.release_hook(generation);
                        if round % 7 == 0 {
                            thread::sleep(Duration::from_micros(200));
                        }
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().expect("worker thread panicked (an acquire failed or timed out)");
        }
        settle_released(&router, &log);
        assert!(log.violations().is_empty(), "{:?}", log.violations());
        assert_eq!(log.installs(), log.uninstalls(), "no leaked hook after the storm");
        // Listener is now idle (sleeping until a message). A fresh acquire/release and shutdown must not hang.
        let started = Instant::now();
        router.acquire_hook(9_999_999).expect("acquire at an idle listener");
        assert!(started.elapsed() < Duration::from_secs(1), "idle acquire took {:?}", started.elapsed());
        router.release_hook(9_999_999);
        settle_released(&router, &log);
        let started = Instant::now();
        router.stop_and_drain().unwrap();
        assert!(started.elapsed() < Duration::from_secs(1), "idle shutdown/drain took {:?}", started.elapsed());
        assert_eq!((log.live(), log.installs(), log.uninstalls()), (0, log.installs(), log.installs()));
    }

    #[test]
    fn sec14_idle_listener_answers_rapid_single_acquire_release_cycles() {
        // Sequential cycles with an idle gap each time: every cycle re-enters the INFINITE sleep.
        let f = Fixture::new();
        let (router, log) = attach(&f);
        for generation in 1..=200u64 {
            let started = Instant::now();
            assert!(router.acquire_hook(generation).is_ok(), "cycle {generation}");
            assert!(started.elapsed() < Duration::from_millis(500), "cycle {generation} took {:?}", started.elapsed());
            router.release_hook(generation);
            if generation % 10 == 0 {
                settle_released(&router, &log);
            }
        }
        settle_released(&router, &log);
        let started = Instant::now();
        router.stop_and_drain().unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    #[test]
    fn sec14_blocked_install_times_out_cleanly_and_the_late_install_is_removed() {
        let f = Fixture::new();
        let (router, log) = attach(&f);
        let gate = Gate::closed();
        log.0.lock().unwrap().gate = Some(gate.clone());
        let started = Instant::now();
        let result = router.acquire_hook(1);
        let took = started.elapsed();
        assert_eq!(result, Err(SnipError::Inactive), "a hung SetWindowsHookExW fails the snip start cleanly");
        assert!(took >= Duration::from_millis(1500) && took < Duration::from_secs(4), "bounded wait, took {took:?}");
        assert!(!router.hook_installed(), "nothing is live while the install is still blocked");
        // The late install completes; the release queued behind the acquire must remove it again.
        gate.open();
        wait_until("late install removed by the queued release", || {
            log.installs() == 1 && log.uninstalls() == 1 && log.live() == 0 && !router.hook_installed()
        });
        // A following generation works normally (gate stays open).
        router.acquire_hook(2).expect("next generation acquires after a timed-out one");
        assert!(router.hook_installed() && log.live() == 1);
        router.release_hook(2);
        settle_released(&router, &log);
        router.stop_and_drain().unwrap();
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }

    struct DiagDir(std::path::PathBuf);
    impl Drop for DiagDir {
        fn drop(&mut self) {
            for _ in 0..60 {
                if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
    fn hook_released(d: &crate::snipping::diagnostics::Diagnostics) -> u64 {
        serde_json::to_value(d.snapshot()).unwrap()["hook_released"]
            .as_u64()
            .expect("snapshot exposes a numeric hook_released counter")
    }

    #[test]
    fn sec14_hook_released_diagnostic_counts_each_uninstall_exactly_once() {
        use crate::snipping::diagnostics::Diagnostics;
        let approved = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("Temp/opencode");
        let dir = approved.join(format!("snip-hook-released-test-{}-{:?}", std::process::id(), thread::current().id()).replace(['(', ')'], ""));
        std::fs::create_dir_all(&dir).unwrap();
        let _cleanup = DiagDir(dir.clone());
        std::fs::write(dir.join("snip-escape-diagnostics.enable"), b"synthetic-test-only").unwrap();
        let diagnostics = Diagnostics::start(&dir).expect("owned marker enables diagnostics");

        let f = Fixture::new();
        f.runtime.coordinator.set_diagnostics(diagnostics.clone());
        let (router, log) = attach(&f);
        assert_eq!(hook_released(&diagnostics), 0, "nothing released before any snip");
        for cycle in 1..=3u64 {
            router.acquire_hook(cycle).unwrap();
            assert_eq!(hook_released(&diagnostics), cycle - 1, "install alone records no release");
            router.release_hook(cycle);
            settle_released(&router, &log);
            assert_eq!(hook_released(&diagnostics), cycle, "exactly one HookReleased per uninstall");
            // Stale, duplicate and unknown releases do not uninstall and must not be counted.
            router.release_hook(cycle);
            router.release_hook(9_000 + cycle);
            thread::sleep(Duration::from_millis(60));
            assert_eq!(hook_released(&diagnostics), cycle, "no-op releases are not counted");
        }
        // Shutdown with a live hook uninstalls it once: that is also one HookReleased.
        router.acquire_hook(10).unwrap();
        router.stop_and_drain().unwrap();
        assert_eq!(log.uninstalls(), 4);
        assert_eq!(hook_released(&diagnostics), 4, "drain-time uninstall is recorded exactly once");
        assert!(log.violations().is_empty(), "{:?}", log.violations());
    }
}
