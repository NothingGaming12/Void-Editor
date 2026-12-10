//! Child processes and background threads: the small platform-specific
//! surface the rest of the editor shares.
//!
//! Everything that differs between Linux and Windows lives in this file
//! (`nice`/`ionice`, `PR_SET_PDEATHSIG`, `/proc`, `setpriority`), so a Windows
//! port adds its own `cfg` implementations here (job objects, priority
//! classes, `OpenProcess`) and no call site changes.

use std::process::Command;

/// A command for a low-priority background child (`program` runs with low CPU
/// and idle I/O priority: playback always wins). The caller adds the
/// arguments. Linux: `nice -n 15 ionice -c 3 <program>`.
pub fn background_command(program: &str) -> Command {
    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("nice");
        cmd.args(["-n", "15", "ionice", "-c", "3", program]);
        cmd
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Windows: start with BELOW_NORMAL / IDLE priority classes (Phase 9).
        Command::new(program)
    }
}

/// Make a child process die with us. On Linux the kernel sends it SIGKILL
/// when the thread that spawned it exits, even if we're killed outright. The
/// flag survives the `nice` → `ionice` → `ffmpeg` exec chain.
#[cfg(target_os = "linux")]
pub fn die_with_parent(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: prctl is async-signal-safe and only affects the child.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Make a child process die with us (not implemented off Linux).
#[cfg(not(target_os = "linux"))]
pub fn die_with_parent(_cmd: &mut Command) {
    // Windows: use a job object with JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE (Phase 9).
}

/// Whether a process with this id exists. Linux: `/proc/<pid>`. Off Linux
/// nothing can be told yet, so this says `false` (Windows: `OpenProcess`).
pub fn process_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// Pause a background child (Linux: `SIGSTOP`) so it stops competing with
/// playback for the CPU and the GPU's video engine. A paused child still dies
/// with us ([`die_with_parent`] sends `SIGKILL`, which a stopped process
/// takes). Failure (the child already exited) is harmless.
pub fn suspend_process(pid: u32) {
    #[cfg(target_os = "linux")]
    // SAFETY: kill only sends a signal; a stale pid is reported as an error.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGSTOP);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = pid; // Windows: NtSuspendProcess (Phase 9).
}

/// Resume a child paused by [`suspend_process`] (Linux: `SIGCONT`).
pub fn resume_process(pid: u32) {
    #[cfg(target_os = "linux")]
    // SAFETY: as in `suspend_process`.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGCONT);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = pid; // Windows: NtResumeProcess (Phase 9).
}

/// Background work: lower the calling thread's CPU priority (Linux:
/// per-thread nice 10). Failure is harmless.
pub fn lower_thread_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: setpriority on the calling thread's id; failure is harmless.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_suspended_child_stops_until_resumed() {
        let state = |pid: u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            // The state letter follows the parenthesised command name.
            stat.rsplit_once(") ").and_then(|(_, rest)| rest.chars().next())
        };
        let wait_for = |pid: u32, want: char| {
            (0..200).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(5));
                state(pid) == Some(want)
            })
        };
        let mut child = Command::new("sleep").arg("5").spawn().expect("spawn sleep");
        let pid = child.id();
        suspend_process(pid);
        assert!(wait_for(pid, 'T'), "stopped");
        resume_process(pid);
        assert!(wait_for(pid, 'S'), "running (sleeping) again");
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn own_process_is_alive() {
        assert!(process_alive(std::process::id()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn background_command_wraps_with_nice_and_ionice() {
        let mut cmd = background_command("ffmpeg");
        cmd.arg("-y");
        assert_eq!(cmd.get_program(), "nice");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["-n", "15", "ionice", "-c", "3", "ffmpeg", "-y"]);
    }
}
