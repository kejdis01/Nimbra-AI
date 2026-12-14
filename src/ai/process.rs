//! Running a provider's program safely: no shell, no console window, the prompt on standard
//! input only, its output read whole but capped, a time limit, and a Cancel that works.
//!
//! The program starts suspended, inside a job object that ends everything in it when it is
//! closed (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), and only then runs. So stopping a run, its
//! time running out, or Nimbra itself exiting ends the program and anything it started
//! (`node.exe` under an npm install), with nothing left behind.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// No console window for the program (it would flash up over Nimbra).
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Started with its first thread paused, so it is in the job before it can start anything.
const CREATE_SUSPENDED: u32 = 0x0000_0004;

/// How often a run looks at its program, its clock and its Cancel.
const TICK: Duration = Duration::from_millis(20);

/// Stops a run from another thread (the composer's Cancel, closing the composer).
#[derive(Clone, Default, Debug)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// What to run.
pub struct Spec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Written to its standard input, which is then closed.
    pub stdin: Vec<u8>,
    /// The folder it runs in.
    pub cwd: PathBuf,
    pub timeout: Duration,
    /// Variables taken out of the environment it inherits (besides Nimbra's own `NIMBRA_*`).
    pub env_remove: Vec<&'static str>,
    /// The most of its output kept; the rest is read and dropped, so it never blocks.
    pub stdout_cap: usize,
    pub stderr_cap: usize,
}

impl Spec {
    pub const STDOUT_CAP: usize = 1024 * 1024;
    pub const STDERR_CAP: usize = 64 * 1024;
}

/// How a program ended.
#[derive(Debug)]
pub struct Output {
    /// Its exit code.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Some of its standard output was dropped (past the cap).
    pub truncated: bool,
}

#[derive(Debug)]
pub enum RunError {
    /// It could not be started.
    Start(std::io::Error),
    TimedOut,
    Cancelled,
}

/// Runs it and waits, at most its time limit.
pub fn run(spec: &Spec, cancel: &Cancel) -> Result<Output, RunError> {
    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    let mut command = Command::new(&spec.program);
    command
        .args(&spec.args)
        .current_dir(&spec.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("NIMBRA_")
        {
            command.env_remove(&key);
        }
    }
    for key in &spec.env_remove {
        command.env_remove(key);
    }

    let job = job::Job::new().map_err(RunError::Start)?;
    let mut child = command.spawn().map_err(RunError::Start)?;
    let handle = child.as_raw_handle();
    if let Err(error) = job.adopt(handle, child.id()) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(RunError::Start(error));
    }

    let stdin = child.stdin.take();
    let input = spec.stdin.clone();
    let writer = std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            // A program that stops reading early is not an error here: its exit says how
            // it went.
            let _ = stdin.write_all(&input);
        }
    });
    let stdout = child.stdout.take().map(|out| reader(out, spec.stdout_cap));
    let stderr = child.stderr.take().map(|err| reader(err, spec.stderr_cap));

    let deadline = Instant::now() + spec.timeout;
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status.code()),
            Ok(None) => {}
            Err(_) => break Ok(None),
        }
        if cancel.is_cancelled() {
            break Err(RunError::Cancelled);
        }
        if Instant::now() >= deadline {
            break Err(RunError::TimedOut);
        }
        std::thread::sleep(TICK);
    };
    // Whatever happened, nothing it started outlives the run: that also closes the pipes
    // its children may hold, so the readers below finish.
    job.end();
    let _ = child.wait();
    let _ = writer.join();
    let (stdout, truncated) = stdout.and_then(|r| r.join().ok()).unwrap_or_default();
    let (stderr, _) = stderr.and_then(|r| r.join().ok()).unwrap_or_default();
    ended.map(|code| Output {
        code,
        stdout,
        stderr,
        truncated,
    })
}

/// An empty folder of its own for one run, removed afterwards: the program finds no project
/// settings or instructions there, and leaves nothing behind.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> std::io::Result<Self> {
        let mut bytes = [0u8; 8];
        getrandom::getrandom(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let name: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let dir = std::env::temp_dir().join(format!("nimbra-ai-{name}"));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }

    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Reads a pipe to its end, keeping at most `cap` bytes.
fn reader(
    mut pipe: impl Read + Send + 'static,
    cap: usize,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut dropped = false;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..n.min(room)]);
                    dropped |= n > room;
                }
            }
        }
        (kept, dropped)
    })
}

mod job {
    use std::ffi::c_void;

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
    use windows::core::PCWSTR;

    /// A job object that ends everything in it when it is closed.
    pub struct Job(HANDLE);

    impl Job {
        pub fn new() -> std::io::Result<Self> {
            // SAFETY: a new, unnamed job; its handle is closed on drop; the limits are a
            // plain struct of the size given.
            unsafe {
                let handle = CreateJobObjectW(None, PCWSTR::null()).map_err(to_io)?;
                let job = Self(handle);
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as *const c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
                .map_err(to_io)?;
                Ok(job)
            }
        }

        /// Puts a process started suspended into the job, then lets it run.
        pub fn adopt(&self, process: *mut c_void, pid: u32) -> std::io::Result<()> {
            // SAFETY: `process` is the child's own handle, open for as long as it is.
            unsafe {
                AssignProcessToJobObject(self.0, HANDLE(process)).map_err(to_io)?;
            }
            resume(pid)
        }

        /// Ends everything in the job.
        pub fn end(&self) {
            // SAFETY: the job's own handle.
            unsafe {
                let _ = TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: closed once, here. Closing it ends whatever is still in it.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Lets every thread of a process started suspended run (there is one).
    fn resume(pid: u32) -> std::io::Result<()> {
        let mut resumed = 0;
        // SAFETY: the snapshot and each thread handle are closed below; the entry says its
        // own size.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).map_err(to_io)?;
            let mut entry = THREADENTRY32 {
                dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
                ..Default::default()
            };
            let mut more = Thread32First(snapshot, &mut entry).is_ok();
            while more {
                if entry.th32OwnerProcessID == pid
                    && let Ok(thread) = OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID)
                {
                    if ResumeThread(thread) != u32::MAX {
                        resumed += 1;
                    }
                    let _ = CloseHandle(thread);
                }
                more = Thread32Next(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
        if resumed == 0 {
            return Err(std::io::Error::other(
                "the program's thread could not be started",
            ));
        }
        Ok(())
    }

    fn to_io(error: windows::core::Error) -> std::io::Error {
        std::io::Error::other(error)
    }
}

#[cfg(test)]
pub(super) mod tests {
    //! The program run here is this test binary itself, started again as a fake provider:
    //! `fake_provider` below does what its `AI_FAKE=` argument asks and exits, and does nothing in an
    //! ordinary test run.

    use super::*;

    const MODE: &str = "AI_FAKE";

    /// This test binary, run as a fake provider in `mode`. The mode travels as an argument,
    /// not a shared variable, so tests can run side by side.
    pub fn fake(mode: &str, stdin: &[u8], timeout: Duration) -> Spec {
        Spec {
            program: std::env::current_exe().unwrap(),
            args: vec![
                "ai::process::tests::fake_provider".into(),
                "--exact".into(),
                "--nocapture".into(),
                "--test-threads=1".into(),
                format!("{MODE}={mode}").into(),
            ],
            stdin: stdin.to_vec(),
            cwd: std::env::temp_dir(),
            timeout,
            env_remove: vec![],
            stdout_cap: Spec::STDOUT_CAP,
            stderr_cap: Spec::STDERR_CAP,
        }
    }

    /// The fake provider (see above). Its mode comes as an extra argument (`AI_FAKE=echo`):
    /// to the test harness that is one more name filter, which matches no test.
    #[test]
    fn fake_provider() {
        let Some(mode) = std::env::args()
            .find_map(|arg| arg.strip_prefix(&format!("{MODE}=")).map(str::to_string))
        else {
            return;
        };
        let mut out = std::io::stdout();
        match mode.as_str() {
            "echo" => {
                let mut input = Vec::new();
                std::io::stdin().read_to_end(&mut input).unwrap();
                out.write_all(b"<<").unwrap();
                out.write_all(&input).unwrap();
                out.write_all(b">>").unwrap();
                out.flush().unwrap();
                std::process::exit(0);
            }
            "exit3" => {
                eprint!("something went wrong");
                std::process::exit(3);
            }
            "flood" => {
                let block = vec![b'x'; 64 * 1024];
                for _ in 0..80 {
                    out.write_all(&block).unwrap();
                    std::io::stderr().write_all(&block).unwrap();
                }
                std::process::exit(0);
            }
            "sleep" => {
                std::thread::sleep(Duration::from_secs(60));
                std::process::exit(0);
            }
            "parent" => {
                // Starts a child that would sleep for a minute, writes its pid to the file
                // named by `AI_PIDFILE=`, then sleeps.
                let pid_file = std::env::args()
                    .find_map(|arg| arg.strip_prefix("AI_PIDFILE=").map(str::to_string))
                    .unwrap();
                let child = Command::new(std::env::current_exe().unwrap())
                    .args([
                        "ai::process::tests::fake_provider",
                        "--exact",
                        "--test-threads=1",
                        &format!("{MODE}=sleep"),
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                std::fs::write(&pid_file, child.id().to_string()).unwrap();
                std::thread::sleep(Duration::from_secs(60));
                std::process::exit(0);
            }
            "env" => {
                let leaked: Vec<String> = std::env::vars()
                    .map(|(k, _)| k)
                    .filter(|k| k.to_ascii_uppercase().starts_with("NIMBRA_") || k == "AI_GONE")
                    .collect();
                print!("leaked={}", leaked.join(","));
                out.flush().unwrap();
                std::process::exit(0);
            }
            _ => std::process::exit(99),
        }
    }

    fn stdout(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn the_prompt_goes_through_stdin_whole() {
        let hostile =
            "Hello \" & del /q *.* | echo %PATH% ^ `whoami` $(rm -rf /)\r\nLine 2 ñ 漢字 🙂";
        let spec = fake("echo", hostile.as_bytes(), Duration::from_secs(30));
        let output = run(&spec, &Cancel::new()).unwrap();
        assert_eq!(output.code, Some(0));
        assert!(stdout(&output).contains(&format!("<<{hostile}>>")));
        assert!(!output.truncated);
    }

    #[test]
    fn says_how_it_exited() {
        let spec = fake("exit3", b"", Duration::from_secs(30));
        let output = run(&spec, &Cancel::new()).unwrap();
        assert_eq!(output.code, Some(3));
        assert!(String::from_utf8_lossy(&output.stderr).contains("something went wrong"));
    }

    #[test]
    fn big_output_neither_blocks_nor_grows_past_the_caps() {
        let mut spec = fake("flood", b"", Duration::from_secs(60));
        spec.stdout_cap = 100_000;
        spec.stderr_cap = 10_000;
        let output = run(&spec, &Cancel::new()).unwrap();
        assert_eq!(output.code, Some(0));
        assert_eq!(output.stdout.len(), 100_000);
        assert_eq!(output.stderr.len(), 10_000);
        assert!(output.truncated);
    }

    #[test]
    fn runs_out_of_time() {
        let spec = fake("sleep", b"", Duration::from_millis(1500));
        let started = Instant::now();
        assert!(matches!(
            run(&spec, &Cancel::new()),
            Err(RunError::TimedOut)
        ));
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn cancel_stops_it_soon() {
        let spec = fake("sleep", b"", Duration::from_secs(60));
        let cancel = Cancel::new();
        let stopper = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            stopper.cancel();
        });
        let started = Instant::now();
        assert!(matches!(run(&spec, &cancel), Err(RunError::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_cancelled_run_never_starts() {
        let spec = fake("echo", b"x", Duration::from_secs(30));
        let cancel = Cancel::new();
        cancel.cancel();
        assert!(matches!(run(&spec, &cancel), Err(RunError::Cancelled)));
    }

    #[test]
    fn nothing_it_started_outlives_it() {
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        };

        let pid_file = std::env::temp_dir().join(format!(
            "nimbra-ai-grandchild-{}-{:?}.txt",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&pid_file);
        let mut spec = fake("parent", b"", Duration::from_secs(60));
        spec.args
            .push(format!("AI_PIDFILE={}", pid_file.display()).into());

        // Cancel once the grandchild exists.
        let cancel = Cancel::new();
        let stopper = cancel.clone();
        let watched = pid_file.clone();
        std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(30);
            while !watched.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::sleep(Duration::from_millis(200));
            stopper.cancel();
        });
        assert!(matches!(run(&spec, &cancel), Err(RunError::Cancelled)));

        let pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("the grandchild was started")
            .trim()
            .parse()
            .unwrap();
        let _ = std::fs::remove_file(&pid_file);
        // SAFETY: a handle only to wait on, closed below. A pid already gone cannot be
        // opened, which is just as good.
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let ended = WaitForSingleObject(process, 5000) == WAIT_OBJECT_0;
                let _ = CloseHandle(process);
                assert!(ended, "the grandchild is still running");
            }
        }
    }

    #[test]
    fn nimbras_own_variables_are_not_passed_on() {
        // SAFETY: this test's own variables, which no other test reads.
        unsafe {
            std::env::set_var("NIMBRA_AI_TEST_SECRET", "x");
            std::env::set_var("AI_GONE", "x");
        }
        let mut spec = fake("env", b"", Duration::from_secs(30));
        spec.env_remove = vec!["AI_GONE"];
        let output = run(&spec, &Cancel::new()).unwrap();
        assert!(stdout(&output).contains("leaked="));
        assert!(!stdout(&output).contains("NIMBRA_AI_TEST_SECRET"));
        assert!(!stdout(&output).contains("AI_GONE"));
    }
}
