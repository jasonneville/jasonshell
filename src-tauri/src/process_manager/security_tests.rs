//! SEC-07 + SEC-10 acceptance against existing APIs (real processes, real Win32). RED today.
use super::{
    build_kill_guardrail_plan, plan_identity, validate_kill_guardrail_execution, windows_impl,
    ProcessInfo, ProcessKillConfirmation,
};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_sleeper(marker: &str) -> ChildGuard {
    let mut command = Command::new("cmd.exe");
    command.args(["/c", &format!("ping -n 40 127.0.0.1 >nul & rem {marker}")]);
    let child = crate::process_flags::no_console_window(&mut command)
        .spawn()
        .expect("spawn cmd child");
    ChildGuard(child)
}

fn wait_until(mut condition: impl FnMut() -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn find(processes: &[ProcessInfo], pid: u32) -> &ProcessInfo {
    processes
        .iter()
        .find(|p| p.pid == pid)
        .expect("process listed")
}

fn confirmation_for(process: &ProcessInfo) -> ProcessKillConfirmation {
    ProcessKillConfirmation {
        confirmed_target_pid: process.pid,
        mode: "single".to_string(),
        affected_pids: vec![process.pid],
        descendant_pids: Vec::new(),
        acknowledged_warning_count: 0,
        requires_second_confirmation: true,
        can_execute: true,
        creation_time_100ns: process.creation_time_100ns.clone(),
        normalized_image_path: process.normalized_image_path.clone(),
    }
}

fn synthetic(pid: u32, name: &str, normalized_path: Option<&str>) -> ProcessInfo {
    ProcessInfo {
        pid,
        parent_pid: None,
        parent_name: None,
        name: name.to_string(),
        icon_url: None,
        executable_path: None,
        command_line: None,
        listening_ports: Vec::new(),
        cpu_percent: None,
        memory_bytes: None,
        memory_percent: None,
        gpu_percent: None,
        thread_count: None,
        start_time_ms: None,
        creation_time_100ns: Some("1337".to_string()),
        normalized_image_path: normalized_path.map(str::to_string),
        child_process_count: 0,
        descendant_process_count: 0,
        workspace_hint: None,
        status: "running".to_string(),
        is_killable: true, // even if the list builder said killable, the backend gate must refuse
    }
}

fn system32_lower() -> String {
    format!(
        "{}\\system32",
        std::env::var("SystemRoot")
            .unwrap_or_else(|_| r"C:\Windows".to_string())
            .to_ascii_lowercase()
    )
}

// ---- SEC-10 -------------------------------------------------------------------------------------

#[test]
fn process_list_payload_masks_secrets_in_command_lines() {
    let child = spawn_sleeper("--password=hunter2zzz --token=tok9zzz");
    let pid = child.0.id();
    wait_until(
        || {
            windows_impl::list_processes()
                .ok()
                .and_then(|list| list.into_iter().find(|p| p.pid == pid))
                .is_some_and(|p| p.command_line.is_some())
        },
        "child command line",
    );
    let list = windows_impl::list_processes().expect("list");
    let line = find(&list, pid)
        .command_line
        .clone()
        .expect("command line present");
    assert!(
        !line.contains("hunter2zzz") && !line.contains("tok9zzz"),
        "secret leaked: {line}"
    );
    assert!(line.contains("***"), "mask marker expected: {line}");
    assert!(
        line.contains("ping -n 40"),
        "non-secret text must survive: {line}"
    );
}

// ---- SEC-07 -------------------------------------------------------------------------------------

#[test]
fn process_list_marks_system_and_critical_processes_unkillable() {
    let list = windows_impl::list_processes().expect("list");
    let mut checked = 0;
    for process in &list {
        let name = process.name.to_ascii_lowercase();
        let critical_by_pid = process.pid == 0 || process.pid == 4;
        let critical_by_name = [
            "smss", "csrss", "wininit", "winlogon", "services", "lsass", "lsaiso",
        ]
        .contains(&name.as_str())
            && process
                .normalized_image_path
                .as_deref()
                .map_or(true, |path| path.starts_with(&system32_lower()));
        if critical_by_pid || critical_by_name {
            checked += 1;
            assert!(
                !process.is_killable,
                "{} (pid {}) must not be killable",
                process.name, process.pid
            );
        }
    }
    assert!(
        checked >= 3,
        "expected to find System/csrss/wininit/etc, found {checked}"
    );
}

#[test]
fn kill_gate_refuses_critical_system32_processes_even_when_flagged_killable() {
    let sys32 = system32_lower();
    for name in [
        "smss", "csrss", "wininit", "winlogon", "services", "lsass", "lsaiso",
    ] {
        let path = format!("{sys32}\\{name}.exe");
        let process = synthetic(700, name, Some(&path));
        let error = validate_kill_guardrail_execution(
            std::slice::from_ref(&process),
            700,
            Some(&confirmation_for(&process)),
            999,
        )
        .expect_err(name);
        assert!(error.contains("protected process 700"), "{name}: {error}");
    }
}

#[test]
fn kill_gate_refuses_pid_zero_pid_four_and_self_even_when_flagged_killable() {
    for (pid, name) in [
        (0u32, "System Idle Process"),
        (4, "System"),
        (999, "JasonShell"),
    ] {
        let process = synthetic(pid, name, Some(r"c:\tools\x.exe"));
        let error = validate_kill_guardrail_execution(
            std::slice::from_ref(&process),
            pid,
            Some(&confirmation_for(&process)),
            999,
        )
        .expect_err(name);
        assert!(
            error.contains(&format!("protected process {pid}")),
            "{name}: {error}"
        );
    }
}

#[test]
fn kill_gate_does_not_protect_lookalike_names_outside_system32() {
    for path in [
        r"c:\tmp\lsass.exe",
        r"c:\windows\lsass.exe",
        r"c:\windows\system32\evil\lsass.exe",
    ] {
        let process = synthetic(701, "lsass", Some(path));
        validate_kill_guardrail_execution(
            std::slice::from_ref(&process),
            701,
            Some(&confirmation_for(&process)),
            999,
        )
        .unwrap_or_else(|error| panic!("{path} must stay killable: {error}"));
    }
}

#[test]
fn ordinary_spawned_child_is_still_killable_end_to_end() {
    let child = spawn_sleeper("sec07-regression");
    let pid = child.0.id();
    let mut child = child;
    wait_until(
        || {
            windows_impl::list_processes()
                .ok()
                .and_then(|list| list.into_iter().find(|p| p.pid == pid))
                .is_some_and(|p| {
                    p.creation_time_100ns.is_some() && p.normalized_image_path.is_some()
                })
        },
        "child identity",
    );
    let list = windows_impl::list_processes().expect("list");
    let target = find(&list, pid);
    assert!(
        target.is_killable,
        "ordinary child must be flagged killable"
    );
    let me = std::process::id();
    let preview =
        build_kill_guardrail_plan(&list, pid, false, me).expect("plan for ordinary child");
    let mut confirmation = confirmation_for(target);
    confirmation.descendant_pids = preview.descendant_pids.clone();
    confirmation.acknowledged_warning_count = preview.warnings.len();
    let plan = validate_kill_guardrail_execution(&list, pid, Some(&confirmation), me)
        .expect("gate accepts ordinary child");
    windows_impl::kill_process(pid, &plan_identity(&plan).expect("identity")).expect("kill ok");
    wait_until(|| child.0.try_wait().ok().flatten().is_some(), "child exit");
}
