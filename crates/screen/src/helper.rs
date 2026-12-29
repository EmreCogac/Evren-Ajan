//! The two ends of the pipe: the parent's [`ChildReader`] and the child's
//! [`helper_main`]. The child gets one window to read and nothing else: no
//! key, no settings, and it never touches the network.

use std::{
    ffi::OsString,
    io,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    ReadError,
    runner::{self, Limits, RunError},
    tree::Snapshot,
};

/// The argument that makes the program act as the reading child.
pub const HELPER_ARGUMENT: &str = "--evren-screen-helper";

const LIMITS: Limits = Limits {
    timeout: Duration::from_secs(10),
    max_answer: 512 * 1024,
};

/// Set by [`helper_main`]. A program that does not call it would not act as the
/// child when started again (a desktop app would open a second window), so it
/// is never started.
static CAN_BE_HELPER: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    pub window: i64,
    pub process: u32,
    pub program: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Answer {
    Read(Snapshot),
    Gone,
    Failed,
}

pub trait Reader: Send + Sync {
    fn read(&self, request: &ReadRequest) -> Result<Snapshot, ReadError>;
}

type MakeCommand = Box<dyn Fn() -> io::Result<Command> + Send + Sync>;

/// Reads through a child process.
pub struct ChildReader {
    command: MakeCommand,
    limits: Limits,
}

impl ChildReader {
    /// This program, started again as the helper.
    pub fn system() -> Self {
        Self::with_command(
            Box::new(|| {
                if !crate::AVAILABLE || !CAN_BE_HELPER.load(Ordering::Relaxed) {
                    return Err(io::ErrorKind::Unsupported.into());
                }
                runner::own_program(HELPER_ARGUMENT)
            }),
            LIMITS,
        )
    }

    /// Another child, for tests.
    pub fn with_command(command: MakeCommand, limits: Limits) -> Self {
        Self { command, limits }
    }
}

impl Reader for ChildReader {
    fn read(&self, request: &ReadRequest) -> Result<Snapshot, ReadError> {
        let command = (self.command)().map_err(|_| ReadError::Unavailable)?;
        let request = serde_json::to_vec(request).map_err(|_| ReadError::Failed)?;
        let answer = runner::run(command, &request, self.limits).map_err(|error| match error {
            RunError::TimedOut => ReadError::TimedOut,
            RunError::Start | RunError::TooLarge | RunError::Crashed => ReadError::Failed,
        })?;
        match serde_json::from_slice(&answer) {
            Ok(Answer::Read(snapshot)) if snapshot.is_within_limits() => Ok(snapshot),
            Ok(Answer::Gone) => Err(ReadError::Changed),
            Ok(_) | Err(_) => Err(ReadError::Failed),
        }
    }
}

/// Call this first thing in `main`, with the arguments after the program name.
/// `Some` means this process was the helper: exit with that code at once.
pub fn helper_main(mut arguments: impl Iterator<Item = OsString>) -> Option<i32> {
    CAN_BE_HELPER.store(true, Ordering::Relaxed);
    if arguments.next()? != HELPER_ARGUMENT {
        return None;
    }
    Some(serve())
}

#[cfg(windows)]
fn serve() -> i32 {
    use std::{
        io::{Read as _, Write as _},
        path::Path,
        thread,
        time::Instant,
    };

    use evren_policy::screen::Elevation;

    use crate::{Desktop as _, uia, windows::SystemDesktop};

    /// The walk stops here, so that a partial answer arrives before the parent
    /// gives up.
    const WALK_TIME: Duration = Duration::from_secs(7);
    const MAX_REQUEST_BYTES: u64 = 4096;

    let deadline = Instant::now() + WALK_TIME;
    // The parent kills a child that hangs; this covers a parent that is gone.
    thread::spawn(|| {
        thread::sleep(LIMITS.timeout + Duration::from_secs(5));
        std::process::exit(3);
    });
    let mut request = Vec::new();
    if io::stdin()
        .take(MAX_REQUEST_BYTES)
        .read_to_end(&mut request)
        .is_err()
    {
        return 2;
    }
    let Ok(request) = serde_json::from_slice::<ReadRequest>(&request) else {
        return 2;
    };
    let unchanged = || {
        SystemDesktop.window(request.window).is_some_and(|window| {
            window.process == request.process
                && window.program == Path::new(&request.program)
                && window.elevation == Elevation::Normal
        })
    };
    let answer = if !unchanged() {
        Answer::Gone
    } else {
        match uia::read(request.window, request.process, deadline) {
            Some(snapshot) if unchanged() => Answer::Read(snapshot),
            Some(_) => Answer::Gone,
            None => Answer::Failed,
        }
    };
    let written =
        serde_json::to_writer(io::stdout().lock(), &answer).is_ok() && io::stdout().flush().is_ok();
    i32::from(!written)
}

#[cfg(not(windows))]
fn serve() -> i32 {
    eprintln!("{}", ReadError::Unavailable);
    2
}
