//! `settle_check`, `settle_download` and `update_final_lane` (child module of `updater`, no AppHandle needed).
use super::*;
use crate::updater_machine::{CheckOutcome, DownloadOutcome, UpdateInfo, UpdaterConfig};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

fn pubkey() -> String {
    let line = {
        let mut bytes = b"Ed".to_vec();
        bytes.extend((0..40).map(|index| ((index * 7 + 3) % 256) as u8));
        base64(&bytes)
    };
    base64(format!("untrusted comment: minisign public key: 0123456789ABCDEF\n{line}\n").as_bytes())
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn runtime() -> UpdaterRuntime {
    let config = UpdaterConfig::from_plugin_config(Some(&serde_json::json!({
        "pubkey": pubkey(),
        "endpoints": ["https://updates.example.com/latest.json"],
    })))
    .expect("config");
    UpdaterRuntime::new(UpdaterMachine::new("0.1.0", Ok(config)))
}

fn found(version: &str, size: Option<u64>) -> CheckOutcome {
    CheckOutcome::Found(UpdateInfo {
        version: version.to_string(),
        notes: None,
        size_bytes: size,
        download_url: "https://updates.example.com/setup.exe".to_string(),
    })
}

/// A real staged installer under a sandboxed `%LOCALAPPDATA%` (`StagedInstaller::stage` has no root parameter).
#[cfg(windows)]
fn stage(bytes: &[u8]) -> (StagedInstaller, std::path::PathBuf) {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let _guard = crate::updater_stage::stage_tests::LOCAL_APP_DATA
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let root = std::env::temp_dir().join(format!(
        "jasonshell-updater-glue-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&root).unwrap();
    let previous = std::env::var_os("LOCALAPPDATA");
    std::env::set_var("LOCALAPPDATA", &root);
    let staged = StagedInstaller::stage("0.2.0", bytes).expect("stage");
    match previous {
        Some(value) => std::env::set_var("LOCALAPPDATA", value),
        None => std::env::remove_var("LOCALAPPDATA"),
    }
    (staged, root)
}

fn staged_dir_of(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(root.join("JasonShell").join("updates"))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

// ------------------------------------------------------------------ settle_check

#[test]
fn a_check_that_finds_a_newer_version_offers_it_and_discards_any_older_staged_installer() {
    let runtime = runtime();
    let mut inner = runtime.lock();
    let (old, root) = stage(b"old installer");
    inner.verified = Some(old);
    let ticket = inner.machine.begin_check().expect("check");
    settle_check(&mut inner, ticket, found("0.2.0", Some(10)), None);
    assert!(
        matches!(inner.status(), UpdaterStatus::Available { ref version, .. } if version == "0.2.0")
    );
    assert!(
        inner.verified.is_none(),
        "a new check never keeps an earlier download"
    );
    assert!(
        staged_dir_of(&root).is_empty(),
        "and its directory is removed"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_stale_check_result_changes_nothing() {
    let runtime = runtime();
    let mut inner = runtime.lock();
    let stale = inner.machine.begin_check().expect("check");
    assert_eq!(
        inner.machine.cancel(),
        crate::updater_machine::CancelOutcome::Cancelled
    );
    let (kept, root) = stage(b"kept");
    inner.verified = Some(kept);
    settle_check(&mut inner, stale, found("0.2.0", None), None);
    assert!(
        matches!(inner.status(), UpdaterStatus::Idle { .. }),
        "late result does not resurrect the cancelled check"
    );
    assert!(
        inner.verified.is_some(),
        "a stale result must not drop a staged installer"
    );
    drop(inner);
    drop(runtime);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_check_that_finds_nothing_or_fails_clears_the_offer() {
    for outcome in [
        CheckOutcome::NoUpdate,
        CheckOutcome::Failed(crate::updater_machine::ErrorCode::Network),
    ] {
        let runtime = runtime();
        let mut inner = runtime.lock();
        let ticket = inner.machine.begin_check().unwrap();
        settle_check(&mut inner, ticket, outcome, None);
        assert!(inner.offered.is_none() && inner.verified.is_none());
    }
}

// -------------------------------------------------------------- settle_download

fn available(inner: &mut Inner, size: Option<u64>) -> crate::updater_machine::DownloadTicket {
    let ticket = inner.machine.begin_check().expect("check");
    settle_check(inner, ticket, found("0.2.0", size), None);
    inner.machine.begin_download("0.2.0").expect("download")
}

#[cfg(windows)]
#[test]
fn a_complete_download_keeps_the_staged_installer_and_hands_out_a_fresh_serial() {
    let runtime = runtime();
    let mut inner = runtime.lock();
    let bytes = vec![1_u8; 1000];
    let ticket = available(&mut inner, Some(1000));
    let (staged, root) = stage(&bytes);
    let first = settle_download(
        &mut inner,
        ticket,
        DownloadOutcome::Complete { bytes: 1000 },
        Some(staged),
    );
    assert_eq!(first, Some(1));
    assert!(matches!(
        inner.status(),
        UpdaterStatus::ReadyToInstall { .. }
    ));
    assert!(inner.verified.is_some());
    inner.verified = None; // the idle timer for serial 1 must not drop a later stage
    let ticket = {
        inner.machine.cancel();
        inner.machine.begin_download("0.2.0").expect("again")
    };
    let (again, root2) = stage(&bytes);
    assert_eq!(
        settle_download(
            &mut inner,
            ticket,
            DownloadOutcome::Complete { bytes: 1000 },
            Some(again)
        ),
        Some(2)
    );
    drop(inner);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(root2);
}

#[cfg(windows)]
#[test]
fn every_other_download_outcome_drops_the_staged_installer_and_its_directory() {
    let cases = [
        ("size mismatch", DownloadOutcome::Complete { bytes: 5 }),
        (
            "failure",
            DownloadOutcome::Failed(crate::updater_machine::ErrorCode::Network),
        ),
    ];
    for (name, outcome) in cases {
        let runtime = runtime();
        let mut inner = runtime.lock();
        let ticket = available(&mut inner, Some(1000));
        let (staged, root) = stage(&[2_u8; 1000]);
        assert_eq!(
            settle_download(&mut inner, ticket, outcome, Some(staged)),
            None,
            "{name}"
        );
        assert!(inner.verified.is_none(), "{name}");
        assert!(
            staged_dir_of(&root).is_empty(),
            "{name}: the directory is removed, nothing is left staged"
        );
        assert!(
            !matches!(inner.status(), UpdaterStatus::ReadyToInstall { .. }),
            "{name}"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(windows)]
#[test]
fn a_cancelled_download_cannot_stage_anything_late() {
    let runtime = runtime();
    let mut inner = runtime.lock();
    let ticket = available(&mut inner, Some(1000));
    inner.machine.cancel();
    let (staged, root) = stage(&[3_u8; 1000]);
    assert_eq!(
        settle_download(
            &mut inner,
            ticket,
            DownloadOutcome::Complete { bytes: 1000 },
            Some(staged)
        ),
        None
    );
    assert!(inner.verified.is_none());
    assert!(
        staged_dir_of(&root).is_empty(),
        "a late result is dropped with its files"
    );
    assert!(matches!(inner.status(), UpdaterStatus::Available { .. }));
    let _ = std::fs::remove_dir_all(root);
}

// -------------------------------------------------------------- update_final_lane

#[test]
fn a_quick_install_never_triggers_the_guard() {
    let terminated = Arc::new(AtomicUsize::new(0));
    let seen = terminated.clone();
    let ran = Arc::new(AtomicUsize::new(0));
    let ran_in = ran.clone();
    update_final_lane(
        move || {
            ran_in.fetch_add(1, Ordering::SeqCst);
        },
        Duration::from_millis(300),
        move || {
            seen.fetch_add(1, Ordering::SeqCst);
        },
    );
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        terminated.load(Ordering::SeqCst),
        0,
        "an install that returned in time disarms the guard"
    );
}

#[test]
fn a_stalled_install_is_terminated_by_the_guard_while_it_is_still_stuck() {
    let terminated = Arc::new(AtomicUsize::new(0));
    let seen = terminated.clone();
    let at_guard = Arc::new(StdMutex::new(None));
    let slot = at_guard.clone();
    let started = Instant::now();
    update_final_lane(
        || {
            // Simulates ShellExecute blocked on a prompt: longer than the guard.
            std::thread::sleep(Duration::from_millis(1200));
        },
        Duration::from_millis(250),
        move || {
            seen.fetch_add(1, Ordering::SeqCst);
            *slot.lock().unwrap() = Some(started.elapsed());
        },
    );
    let fired = at_guard
        .lock()
        .unwrap()
        .expect("the guard terminated the stalled install");
    assert!(
        fired >= Duration::from_millis(250),
        "not before the guard: {fired:?}"
    );
    assert!(
        fired < Duration::from_millis(1100),
        "while the install was still stuck: {fired:?}"
    );
    assert_eq!(terminated.load(Ordering::SeqCst), 1, "exactly once");
}

#[test]
fn the_production_guard_outlasts_a_realistic_install_and_stays_below_the_exit_budget() {
    assert!(LAUNCH_GUARD >= Duration::from_secs(2));
    assert!(
        LAUNCH_GUARD <= Duration::from_secs(10),
        "a stalled launch must not hold the exit for long"
    );
}

// ------------------------------------------------------------------ redirect policy

mod redirects {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// A loopback server that answers every request with a 302 to `location`.
    fn redirecting_to(location: impl Fn(u16) -> String + Send + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(4) {
                let Ok(mut stream) = stream else { return };
                let mut buffer = [0_u8; 2048];
                let _ = stream.read(&mut buffer);
                let reply = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    location(port)
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        port
    }

    fn get(port: u16) -> Result<(), reqwest::Error> {
        let client = secure_redirects(reqwest::Client::builder().timeout(Duration::from_secs(5)))
            .build()
            .expect("client");
        tauri::async_runtime::block_on(async move {
            client
                .get(format!("http://127.0.0.1:{port}/start"))
                .send()
                .await
                .map(|_| ())
        })
    }

    #[test]
    fn a_redirect_to_plain_http_is_refused() {
        let port = redirecting_to(|port| format!("http://127.0.0.1:{port}/next"));
        let error = get(port).expect_err("must not follow");
        assert!(
            error.is_redirect(),
            "refused by the redirect policy: {error}"
        );
    }

    #[test]
    fn redirects_carrying_credentials_or_other_schemes_are_refused() {
        for target in [
            "https://user:pw@127.0.0.1:1/x",
            "ftp://127.0.0.1/x",
            "file:///c:/windows/win.ini",
        ] {
            let port = redirecting_to(move |_| target.to_string());
            // Either refused by the policy, or (for a scheme reqwest cannot follow) handed back as the plain 302:
            // in no case is the target contacted.
            if let Err(error) = get(port) {
                assert!(
                    !error.is_connect(),
                    "{target}: never even attempted: {error}"
                );
            }
        }
    }

    #[test]
    fn a_plain_https_redirect_is_followed_by_the_policy() {
        // Nothing listens on the https target: reaching the connect step proves the policy let the redirect through.
        let port = redirecting_to(|_| "https://127.0.0.1:1/next".to_string());
        let error = get(port).expect_err("target is closed");
        assert!(!error.is_redirect(), "the policy followed it: {error}");
    }
}
