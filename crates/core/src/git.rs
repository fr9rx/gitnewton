//! Runs the installed `git`: directly, without a shell or a console window.

use std::{
    ffi::{OsStr, OsString},
    fmt,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

/// More output than this is cut off, so a huge file can't fill the memory.
const MOST_OUTPUT: usize = 64 * 1024 * 1024;

/// Variables that would point Git at another repo than the one asked for.
const FOREIGN: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// `git` could not be started.
    NotStarted,
    Cancelled,
    /// Git said no; the message is its own.
    Failed,
    /// gitnewton refused, usually because something changed since the user looked.
    Refused,
}

#[derive(Clone, Debug)]
pub struct Error {
    pub problem: Problem,
    pub message: String,
}

impl Error {
    pub fn refused(message: impl Into<String>) -> Self {
        Self {
            problem: Problem::Refused,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Stops the commands it was given to, from any thread.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<Running>>);

#[derive(Default)]
struct Running {
    cancelled: bool,
    job: Option<job::Job>,
}

impl Cancel {
    pub fn cancel(&self) {
        let mut running = self.0.lock().unwrap();
        running.cancelled = true;
        if let Some(job) = &running.job {
            job.stop();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }

    /// Takes over a process that just started. Stops it at once if it is too late.
    pub(crate) fn attach(&self, child: &Child) {
        let job = job::Job::with(child);
        let mut running = self.0.lock().unwrap();
        if running.cancelled {
            job.stop();
        }
        running.job = Some(job);
    }

    pub(crate) fn detach(&self) {
        self.0.lock().unwrap().job = None;
    }
}

/// Git in one folder.
#[derive(Clone, Debug)]
pub struct Git {
    folder: PathBuf,
    env: Vec<(OsString, OsString)>,
}

pub struct Output {
    pub text: Vec<u8>,
    pub code: i32,
    /// There was more, but it was cut off.
    pub cut: bool,
    /// What Git said beside its output, also when it succeeded.
    pub notes: Vec<u8>,
}

impl Git {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            env: Vec::new(),
        }
    }

    /// Sets a variable for every command. For tests, which must not see the user's settings.
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn at(&self, folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            env: self.env.clone(),
        }
    }

    /// A command that only looks. It takes no locks, so it can't get in the way of a `git`
    /// the user is running.
    pub fn read<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Call<'_> {
        let mut call = self.write(args);
        call.locks = false;
        call
    }

    /// A command that may change something.
    pub fn write<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Call<'_> {
        Call {
            git: self,
            args: args.into_iter().map(|a| a.as_ref().to_owned()).collect(),
            input: None,
            cancel: Cancel::default(),
            accept: 0,
            limit: MOST_OUTPUT,
            locks: true,
            network: false,
            paths: false,
        }
    }
}

/// A command that is about to run.
pub struct Call<'a> {
    git: &'a Git,
    args: Vec<OsString>,
    input: Option<Vec<u8>>,
    cancel: Cancel,
    accept: i32,
    limit: usize,
    locks: bool,
    network: bool,
    paths: bool,
}

impl Call<'_> {
    /// It is given paths, which are never patterns. Not for commands that run hooks: a
    /// hook would inherit this, and its own patterns would stop working.
    pub fn paths(mut self) -> Self {
        self.paths = true;
        self
    }

    pub fn input(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.input = Some(input.into());
        self
    }

    pub fn cancel(mut self, cancel: &Cancel) -> Self {
        self.cancel = cancel.clone();
        self
    }

    /// Exit codes up to this one are an answer, not a failure.
    pub fn accept(mut self, code: i32) -> Self {
        self.accept = code;
        self
    }

    pub fn limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }

    /// It talks to a remote, so `ssh` must not wait for a password nobody can type.
    pub fn network(mut self) -> Self {
        self.network = true;
        self
    }

    /// Runs it and returns the output as text.
    pub fn text(self) -> Result<String> {
        self.run().map(|output| lossy(&output.text))
    }

    pub fn run(self) -> Result<Output> {
        let mut command = Command::new("git");
        command
            .args([
                "--no-pager",
                "-c",
                "color.ui=false",
                "-c",
                "core.quotePath=false",
            ])
            // Settings that would change what is read here, or write while reading.
            .args(if self.locks {
                &[][..]
            } else {
                &[
                    "-c",
                    "diff.autoRefreshIndex=false",
                    "-c",
                    "log.showRoot=true",
                ][..]
            })
            .args(&self.args)
            .current_dir(&self.git.folder)
            .stdin(if self.input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in FOREIGN {
            command.env_remove(name);
        }
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            // Git's word for an editor that does nothing.
            .env("GIT_EDITOR", ":");
        if self.paths {
            command.env("GIT_LITERAL_PATHSPECS", "1");
        }
        if !self.locks {
            command.env("GIT_OPTIONAL_LOCKS", "0");
        }
        if self.network && !self.git.has_own_ssh() {
            command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        command.envs(self.git.env.iter().map(|(name, value)| (name, value)));
        without_console(&mut command);

        let mut child = command.spawn().map_err(|error| Error {
            problem: Problem::NotStarted,
            message: if error.kind() == std::io::ErrorKind::NotFound && self.git.folder.is_dir() {
                "Git was not found. Install Git for Windows, then try again.".into()
            } else {
                format!(
                    "Git could not start in {}: {error}",
                    self.git.folder.display()
                )
            },
        })?;
        self.cancel.attach(&child);

        // All three streams at once, or a full pipe could block both sides.
        if let Some((input, mut stdin)) = self.input.zip(child.stdin.take()) {
            thread::spawn(move || {
                // Fails when Git stops reading early; its exit code tells the story.
                let _ = stdin.write_all(&input);
            });
        }
        let errors = Reader::start(child.stderr.take(), MOST_OUTPUT);
        let output = Reader::start(child.stdout.take(), self.limit);
        let status = child.wait();
        // A hook may have started a program that goes on and keeps the streams open. Git
        // itself is done, so whatever it said arrives at once.
        let patience = Duration::from_secs(if self.locks { 1 } else { 10 });
        let (mut text, whole) = output.finish(patience);
        let (errors, _) = errors.finish(patience);
        let cut = text.len() > self.limit;
        text.truncate(self.limit);
        let cancelled = self.cancel.is_cancelled();
        self.cancel.detach();
        if cancelled {
            return Err(Error {
                problem: Problem::Cancelled,
                message: "Cancelled".into(),
            });
        }
        // Reading must never go on with a part of the answer. Only commands that change
        // something run hooks, and nothing depends on their output.
        let code = match status {
            Ok(status) if whole || self.locks => status.code().unwrap_or(-1),
            _ => -1,
        };
        if !cut && !(0..=self.accept).contains(&code) {
            let mut message = lossy(&errors).trim().to_owned();
            if message.is_empty() {
                // Some commands, such as `commit`, explain themselves on the other stream.
                message = lossy(&text).trim().to_owned();
            }
            if message.is_empty() {
                message = format!("Git stopped with code {code}");
            }
            return Err(Error {
                problem: Problem::Failed,
                message,
            });
        }
        Ok(Output {
            text,
            code,
            cut,
            notes: errors,
        })
    }
}

/// Reads one of a program's streams on its own thread.
pub(crate) struct Reader {
    text: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

impl Reader {
    /// Stops soon after `limit`. Git then can't write any more and ends, too.
    pub(crate) fn start(stream: Option<impl Read + Send + 'static>, limit: usize) -> Self {
        let text = Arc::new(Mutex::new(Vec::new()));
        let (tell, done) = mpsc::channel();
        if let Some(mut stream) = stream {
            let text = text.clone();
            thread::spawn(move || {
                let mut part = vec![0; 64 * 1024];
                while let Ok(length @ 1..) = stream.read(&mut part) {
                    let mut text = text.lock().unwrap();
                    text.extend_from_slice(&part[..length]);
                    if text.len() > limit {
                        break;
                    }
                }
                drop(stream);
                let _ = tell.send(());
            });
        }
        Self { text, done }
    }

    /// What arrived, and whether that is everything. Call it when the program has ended.
    pub(crate) fn finish(self, patience: Duration) -> (Vec<u8>, bool) {
        let whole = self.done.recv_timeout(patience).is_ok();
        (std::mem::take(&mut *self.text.lock().unwrap()), whole)
    }
}

impl Git {
    fn has_own_ssh(&self) -> bool {
        std::env::var_os("GIT_SSH_COMMAND").is_some()
            || std::env::var_os("GIT_SSH").is_some()
            || self
                .read(["config", "--get", "core.sshCommand"])
                .accept(1)
                .run()
                .is_ok_and(|output| output.code == 0)
    }
}

pub fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
pub(crate) fn without_console(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn without_console(_: &mut Command) {}

/// `git.exe` starts other programs, which would outlive it. A job stops all of them.
#[cfg(windows)]
mod job {
    use std::{os::windows::io::AsRawHandle as _, process::Child};

    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject},
    };

    pub struct Job(Option<HANDLE>);

    // SAFETY: a job handle may be used from any thread.
    unsafe impl Send for Job {}

    impl Job {
        pub fn with(child: &Child) -> Self {
            // SAFETY: both handles are open, and the job's is closed in `drop`.
            unsafe {
                let job = CreateJobObjectW(None, None).ok();
                if let Some(job) = job {
                    let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()));
                }
                Self(job)
            }
        }

        pub fn stop(&self) {
            if let Some(job) = self.0 {
                // SAFETY: the handle is open until `drop`.
                unsafe {
                    let _ = TerminateJobObject(job, 1);
                }
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            if let Some(job) = self.0 {
                // SAFETY: nothing else closes it.
                unsafe {
                    let _ = CloseHandle(job);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod job {
    pub struct Job;

    impl Job {
        pub fn with(_: &std::process::Child) -> Self {
            Self
        }

        pub fn stop(&self) {}
    }
}
