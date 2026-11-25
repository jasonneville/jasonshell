//! Process counting of the installer helper against a real process (child module of `installer_helper`).
//!
//! The fixture is a copy of `ping.exe` named `jason-shell.exe` in a temporary directory, started and ended by this test
//! only. It is never the real shell, and nothing here terminates anything but that child.
use super::*;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

struct Impostor {
    child: Child,
    dir: PathBuf,
}

impl Impostor {
    fn start(tag: &str) -> Option<Self> {
        let ping = Path::new(r"C:\Windows\System32\PING.EXE");
        if !ping.exists() {
            return None;
        }
        let dir =
            std::env::temp_dir().join(format!("jasonshell-helper-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let exe = dir.join(IMAGE_NAME);
        std::fs::copy(ping, &exe).ok()?;
        let child = Command::new(&exe)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .ok()?;
        Some(Self { child, dir })
    }
}

impl Drop for Impostor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_jason_shell_exe_from_any_directory_blocks_the_installer() {
    let Some(impostor) = Impostor::start("any-dir") else {
        return;
    };
    let sid = win::current_user_sid_string();
    // Not the install directory, not this process: the stock kill macro matches by name only, so it still counts.
    assert!(any_image_running(sid.as_deref(), std::process::id()));
    assert_eq!(
        presence_of(impostor.child.id(), sid.as_deref()),
        Presence::Running
    );
}

#[test]
fn an_exited_process_no_longer_counts_but_an_unreadable_user_does() {
    let Some(mut impostor) = Impostor::start("gone") else {
        return;
    };
    let pid = impostor.child.id();
    let sid = win::current_user_sid_string();
    assert_eq!(
        presence_of(pid, None),
        Presence::Unknown,
        "no user to compare with: fail closed"
    );
    impostor.child.kill().expect("end the fixture child");
    impostor.child.wait().expect("reaped");
    assert_eq!(presence_of(pid, sid.as_deref()), Presence::Gone);
}
