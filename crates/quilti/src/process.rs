//! Launching user programs.

/// Runs `cmd` through `/bin/sh -c`, detached from the compositor. Returns the pid.
///
/// The child gets an empty signal mask (calloop blocks SIGINT/SIGTERM on our
/// thread and masks are inherited across exec, which would break Ctrl+C in
/// terminals), its own session, and a reaper thread so it never lingers as a
/// zombie.
pub fn spawn(cmd: &str) -> std::io::Result<u32> {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new("/bin/sh");
    command.arg("-c").arg(cmd);
    // SAFETY: only async-signal-safe libc calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            let mut empty: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            libc::pthread_sigmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    let pid = child.id();
    std::thread::Builder::new()
        .name(format!("reap-{pid}"))
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_for_file(path: &std::path::Path) -> String {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(s) = std::fs::read_to_string(path)
                && !s.is_empty()
            {
                return s;
            }
            assert!(Instant::now() < deadline, "child never wrote {path:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn spawned_child_has_empty_signal_mask() {
        // calloop's signal source blocks SIGINT/SIGTERM on this thread, like in main.
        let _signals = calloop::signals::Signals::new(&[
            calloop::signals::Signal::SIGINT,
            calloop::signals::Signal::SIGTERM,
        ])
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("mask");
        spawn(&format!("grep SigBlk /proc/self/status > {}", out.display())).unwrap();
        let line = wait_for_file(&out);
        let mask = line.split_whitespace().nth(1).unwrap();
        assert!(
            mask.chars().all(|c| c == '0'),
            "blocked signals leaked to child: {line}"
        );
    }

    #[test]
    fn exited_child_is_reaped() {
        let pid = spawn("true").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        assert!(!status.contains("State:\tZ"), "child {pid} left as a zombie");
    }
}
