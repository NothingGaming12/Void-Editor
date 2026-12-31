//! Child processes and background threads: the small platform-specific
//! surface the rest of the editor shares.
//!
//! Everything that differs between Linux and Windows lives in this file
//! (Linux: `nice`/`ionice`, `PR_SET_PDEATHSIG`, `/proc`, `setpriority`,
//! signals; Windows: a kill-on-close Job Object, priority classes,
//! `OpenProcess`, `NtSuspendProcess`, thread background mode), so call sites
//! never name a platform.

use std::ffi::OsStr;
use std::process::Command;

/// `CREATE_NO_WINDOW`: a console child of a GUI app opens no console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A command for any child the editor runs. Linux: plain `Command::new`.
/// Windows: no console window flashes up (the app is a GUI-subsystem exe).
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// A command for a low-priority background child (`program` runs with low CPU
/// and idle I/O priority: playback always wins). The caller adds the
/// arguments. Linux: `nice -n 15 ionice -c 3 <program>`. Windows:
/// `IDLE_PRIORITY_CLASS`, no console window.
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("nice");
        cmd.args(["-n", "15", "ionice", "-c", "3"]).arg(program);
        cmd
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const IDLE_PRIORITY_CLASS: u32 = 0x0000_0040;
        let mut cmd = Command::new(program);
        cmd.creation_flags(CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS);
        cmd
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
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

/// Make a child process die with us. Windows: nothing to set before the
/// spawn; [`spawn_tied`] puts the child into the editor's kill-on-close Job
/// Object right after it. Elsewhere: not implemented.
#[cfg(not(target_os = "linux"))]
pub fn die_with_parent(_cmd: &mut Command) {}

/// Spawn `cmd` so the child dies with the editor, even when the editor is
/// killed: [`die_with_parent`], then (Windows) the child joins the Job
/// Object made by [`init`], whose last handle closes when the editor's
/// process ends and so kills every process in it (suspended ones too).
///
/// Only the children given to this join the job, not the editor itself, so a
/// browser or Explorer window the editor opens never closes with it. On
/// Windows there is a moment between the spawn and the assignment in which a
/// kill of the editor would leave the child running; it is microseconds long.
pub fn spawn_tied(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    die_with_parent(cmd);
    let child = cmd.spawn()?;
    #[cfg(windows)]
    win::adopt(&child);
    Ok(child)
}

/// Call once at start (before any child is spawned). Windows: creates the
/// Job Object [`spawn_tied`] uses (a failure is logged and children are then
/// simply not tied). Elsewhere it does nothing.
pub fn init() {
    #[cfg(windows)]
    let _ = win::job();
}

#[cfg(windows)]
mod win {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SUSPEND_RESUME};

    /// The editor's kill-on-close job, as an integer (a raw `HANDLE` is not
    /// `Send`). Never closed: the system closes it when the process ends.
    pub(super) fn job() -> Option<HANDLE> {
        static JOB: OnceLock<Option<usize>> = OnceLock::new();
        JOB.get_or_init(|| {
            // SAFETY: plain Win32 calls; the struct is plain data and sized right.
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    log::warn!("couldn't create a job object: {}", std::io::Error::last_os_error());
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    log::warn!("couldn't set up the job object: {}", std::io::Error::last_os_error());
                    CloseHandle(h);
                    return None;
                }
                Some(h as usize)
            }
        })
        .map(|h| h as HANDLE)
    }

    /// Put a freshly spawned child into the job (failure is logged).
    pub(super) fn adopt(child: &std::process::Child) {
        use std::os::windows::io::AsRawHandle;
        let Some(job) = job() else { return };
        // SAFETY: both handles are valid for the duration of the call.
        if unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } == 0 {
            log::warn!("couldn't tie child {} to the editor: {}", child.id(), std::io::Error::last_os_error());
        }
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        /// Undocumented but stable since Windows XP (Process Explorer and
        /// Resource Monitor's "Suspend process" use it): suspends every
        /// thread of the process at once, unlike a `SuspendThread` loop that
        /// races with threads created meanwhile. `NtResumeProcess` undoes it.
        fn NtSuspendProcess(process: HANDLE) -> i32;
        fn NtResumeProcess(process: HANDLE) -> i32;
    }

    /// Process `pid`'s creation time (100 ns units since 1601), `None` when
    /// it can't be opened.
    pub(super) fn start_time(pid: u32) -> Option<u64> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetProcessTimes, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY: a handle we open and close; the out-structs are plain data.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut t: [FILETIME; 4] = std::mem::zeroed();
            let [created, exited, kernel, user] = &mut t;
            let ok = GetProcessTimes(h, created, exited, kernel, user) != 0;
            CloseHandle(h);
            ok.then(|| (u64::from(t[0].dwHighDateTime) << 32) | u64::from(t[0].dwLowDateTime))
        }
    }

    /// Suspend (`true`) or resume (`false`) process `pid`; failure (it exited) is harmless.
    pub(super) fn set_suspended(pid: u32, suspended: bool) {
        // SAFETY: a handle we open and close; the nt calls only take it.
        unsafe {
            let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
            if h.is_null() {
                return;
            }
            let status = if suspended { NtSuspendProcess(h) } else { NtResumeProcess(h) };
            if status < 0 {
                log::debug!("suspend({suspended}) of {pid} failed: NTSTATUS {status:#x}");
            }
            CloseHandle(h);
        }
    }
}

/// Whether a process with this id exists. Linux: `/proc/<pid>`. Windows:
/// `OpenProcess` + `GetExitCodeProcess` (a pid we may not open, such as
/// another user's, counts as alive: the safe answer for every caller).
#[cfg(not(windows))]
pub fn process_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// Whether a process with this id exists (see the non-Windows twin).
#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: plain Win32 calls on a handle we own and close.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        !ok || code == STILL_ACTIVE as u32
    }
}

/// How a registry names this process (the export in-progress list). Linux:
/// the pid. Windows: `<pid>.<creation time>`, because Windows reuses pids
/// quickly and a dead editor's pid taken by another program would keep its
/// partial exports from being cleaned up (audit bug 17).
pub fn own_token() -> String {
    #[cfg(windows)]
    if let Some(t) = win::start_time(std::process::id()) {
        return format!("{}.{t}", std::process::id());
    }
    std::process::id().to_string()
}

/// Whether the process an [`own_token`] names still runs. A bare pid (all
/// Linux tokens, and lines older Windows builds wrote) checks the pid only.
pub fn token_alive(token: &str) -> bool {
    let (pid, start) = match token.split_once('.') {
        Some((pid, start)) => (pid, start.parse::<u64>().ok()),
        None => (token, None),
    };
    let Ok(pid) = pid.parse::<u32>() else { return false };
    if !process_alive(pid) {
        return false;
    }
    #[cfg(windows)]
    if let (Some(want), Some(now)) = (start, win::start_time(pid)) {
        return want == now;
    }
    let _ = start;
    true
}

/// Whether the process `pid` that was running at `unix` (seconds since the
/// epoch) still runs. A process that started later only got its number:
/// after a restart Windows hands the same few thousand ids out again.
pub fn process_alive_since(pid: u32, unix: u64) -> bool {
    match started_at(pid) {
        // Whole seconds on both sides, and Linux counts from a rounded boot time.
        Some(started) => process_alive(pid) && started <= unix + 2,
        // Windows: a process of this user can always be asked, so it is not ours.
        None if cfg!(windows) => false,
        None => process_alive(pid),
    }
}

/// When process `pid` started, seconds since the epoch.
fn started_at(pid: u32) -> Option<u64> {
    #[cfg(windows)]
    {
        // 100 ns steps since 1601.
        win::start_time(pid).map(|t| (t / 10_000_000).saturating_sub(11_644_473_600))
    }
    #[cfg(not(windows))]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name (2nd field) can hold spaces and brackets; the start is the 22nd, in 1/100 s since boot.
        let ticks: u64 = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()?;
        let boot = std::fs::read_to_string("/proc/stat").ok()?;
        let boot: u64 = boot.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok()?;
        Some(boot + ticks / 100)
    }
}

/// This process's memory in bytes: (resident now, peak resident). Linux:
/// `VmRSS` / `VmHWM` of `/proc/self/status`; Windows: the working set and
/// its peak. For benchmarks; `None` where it can't be read.
pub fn memory_usage() -> Option<(u64, u64)> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let kb = |key: &str| {
            status
                .lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
                .map(|kb| kb * 1024)
        };
        Some((kb("VmRSS")?, kb("VmHWM")?))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: the pseudo-handle needs no closing; the struct is plain data.
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            c.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            (GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) != 0)
                .then_some((c.WorkingSetSize as u64, c.PeakWorkingSetSize as u64))
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// How many direct children of this process run the program `name`
/// (`"ffmpeg"`; on Windows `ffmpeg.exe`, case ignored). Linux scans `/proc`,
/// Windows takes a Toolhelp32 process snapshot. For benchmarks and tests
/// that check nothing is left running.
pub fn count_children_named(name: &str) -> usize {
    let me = std::process::id();
    #[cfg(target_os = "linux")]
    {
        let me = me.to_string();
        std::fs::read_dir("/proc")
            .map(|d| {
                d.flatten()
                    .filter(|e| {
                        let stat = std::fs::read_to_string(e.path().join("stat")).unwrap_or_default();
                        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
                        comm.trim() == name && stat.split_whitespace().nth(3) == Some(me.as_str())
                    })
                    .count()
            })
            .unwrap_or(0)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        };
        let want = format!("{name}.exe");
        let mut n = 0;
        // SAFETY: a snapshot handle we close; the entry struct is plain data.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return 0;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snap, &mut e) != 0;
            while more {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let exe = String::from_utf16_lossy(&e.szExeFile[..len]);
                let ours =
                    e.th32ParentProcessID == me && (exe.eq_ignore_ascii_case(&want) || exe.eq_ignore_ascii_case(name));
                // The snapshot can still list a child that has just exited (#100).
                if ours && process_alive(e.th32ProcessID) {
                    n += 1;
                }
                more = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        n
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (me, name);
        0
    }
}

/// Pause a background child (Linux: `SIGSTOP`; Windows: `NtSuspendProcess`)
/// so it stops competing with playback for the CPU and the GPU's video
/// engine. A paused child still dies with us ([`die_with_parent`] sends
/// `SIGKILL`, which a stopped process takes; a Job Object kills suspended
/// processes too). Failure (the child already exited) is harmless.
pub fn suspend_process(pid: u32) {
    #[cfg(target_os = "linux")]
    // SAFETY: kill only sends a signal; a stale pid is reported as an error.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGSTOP);
    }
    #[cfg(windows)]
    win::set_suspended(pid, true);
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = pid;
}

/// Resume a child paused by [`suspend_process`] (Linux: `SIGCONT`).
pub fn resume_process(pid: u32) {
    #[cfg(target_os = "linux")]
    // SAFETY: as in `suspend_process`.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGCONT);
    }
    #[cfg(windows)]
    win::set_suspended(pid, false);
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = pid;
}

/// Windows release builds are GUI-subsystem exes (no console window opens
/// with the editor). When started from a terminal, borrow that terminal's
/// console so `--help`, `--bench-play` and the log still print. Call first
/// thing in `main`. Elsewhere this does nothing.
pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetConsoleWindow};
        // SAFETY: plain Win32 calls; failure (no parent console, or one
        // already attached as in debug builds) is harmless.
        unsafe {
            if GetConsoleWindow().is_null() {
                AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}

/// Background work: lower the calling thread's CPU priority (Linux:
/// per-thread nice 10; Windows: background mode, which also lowers the
/// thread's I/O and memory priority). Failure is harmless.
pub fn lower_thread_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: setpriority on the calling thread's id; failure is harmless.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
    }
    #[cfg(windows)]
    // SAFETY: the pseudo-handle of the calling thread needs no closing.
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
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

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn memory_and_children_are_measured() {
        let (now, peak) = memory_usage().expect("memory usage");
        assert!(now > 0 && peak >= now, "{now} / {peak}");
        let (program, args): (&str, &[&str]) =
            // (`sleep` would race with the suspend test, which runs one too.)
            if cfg!(windows) { ("ping", &["-n", "30", "127.0.0.1"]) } else { ("tail", &["-f", "/dev/null"]) };
        let before = count_children_named(program);
        let mut child = command(program).args(args).stdout(std::process::Stdio::null()).spawn().expect("spawn");
        assert_eq!(count_children_named(program), before + 1);
        child.kill().expect("kill");
        // Reap it. On Windows `wait` returns once the process object is signalled, but the process
        // snapshot can keep listing the dead process for a moment while the system tears it down
        // (seen on the CI runner), so a killed child stops being counted only eventually.
        child.wait().expect("wait");
        let mut last = count_children_named(program);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while last != before && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
            last = count_children_named(program);
        }
        assert_eq!(last, before, "a killed `{program}` child was still counted after 5 s (before: {before})");
    }

    #[test]
    fn own_process_is_alive() {
        assert!(process_alive(std::process::id()));
    }

    #[cfg(windows)]
    #[test]
    fn an_exited_child_is_not_alive() {
        let mut child = command("cmd").args(["/C", "exit 0"]).spawn().expect("spawn cmd");
        let pid = child.id();
        // While we hold the child's handle its pid can't be reused, and an
        // exited process answers with its exit code, not STILL_ACTIVE.
        child.wait().unwrap();
        assert!(!process_alive(pid));
    }

    /// CPU time (kernel + user, 100 ns units) a process has used so far.
    #[cfg(windows)]
    fn cpu_time(child: &std::process::Child) -> u64 {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetProcessTimes;
        let mut t: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [c, e, k, u] = &mut t;
        // SAFETY: the child's handle is valid while we hold `child`.
        assert!(unsafe { GetProcessTimes(child.as_raw_handle(), c, e, k, u) } != 0);
        let ft = |f: &FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        ft(&t[2]) + ft(&t[3])
    }

    /// Windows twin of `a_suspended_child_stops_until_resumed`: a busy child
    /// uses no CPU while suspended and does again once resumed.
    #[cfg(windows)]
    #[test]
    fn a_suspended_child_stops_until_resumed_windows() {
        use std::os::windows::process::CommandExt;
        use std::time::Duration;
        // cmd's endless `for /L` loop keeps one core busy.
        let mut child = command("cmd").raw_arg("/D /C \"for /L %i in (0,0,1) do @rem\"").spawn().expect("spawn cmd");
        std::thread::sleep(Duration::from_millis(300));
        let pid = child.id();
        suspend_process(pid);
        std::thread::sleep(Duration::from_millis(100)); // in-flight work settles
        let a = cpu_time(&child);
        std::thread::sleep(Duration::from_millis(400));
        let b = cpu_time(&child);
        assert!(b - a < 10_000, "suspended child used {} ms of CPU", (b - a) / 10_000);
        resume_process(pid);
        std::thread::sleep(Duration::from_millis(400));
        let c = cpu_time(&child);
        assert!(c - b > 1_000_000, "resumed child used only {} ms of CPU", (c - b) / 10_000);
        let _ = child.kill();
        let _ = child.wait();
    }

    /// A tied child is in the editor's kill-on-close job (so it dies with us).
    #[cfg(windows)]
    #[test]
    fn tied_children_join_the_kill_on_close_job() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;
        init();
        let job = win::job().expect("job object");
        let mut child = spawn_tied(command("cmd").args(["/C", "ping -n 3 127.0.0.1 >NUL"])).expect("spawn");
        let mut inside = 0;
        // SAFETY: valid handles for the call.
        assert!(unsafe { IsProcessInJob(child.as_raw_handle(), job, &mut inside) } != 0);
        assert!(inside != 0, "the child is in the job");
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn a_reused_pid_is_not_the_process_from_before() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let me = std::process::id();
        assert!(process_alive_since(me, now));
        // Written an hour before this process started: by another one with its number.
        assert!(!process_alive_since(me, now - 3600));
        assert!(!process_alive_since(0x7fff_fff0, now));
    }

    #[test]
    fn tokens_name_this_process_and_reject_dead_or_reused_ones() {
        let me = own_token();
        assert!(token_alive(&me), "{me}");
        assert!(token_alive(&std::process::id().to_string()), "a bare pid still works");
        assert!(!token_alive("not-a-pid"));
        #[cfg(target_os = "linux")]
        assert_eq!(me, std::process::id().to_string(), "Linux registries keep plain pids");
        #[cfg(windows)]
        {
            let (pid, start) = me.split_once('.').expect("pid.start");
            assert_eq!(pid, std::process::id().to_string());
            // Same pid, different start time: another process took the pid.
            let other = start.parse::<u64>().unwrap() + 1;
            assert!(!token_alive(&format!("{pid}.{other}")));
        }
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
