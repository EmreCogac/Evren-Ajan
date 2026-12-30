//! The two ends of the pipe: the parent's [`ChildReader`] and the child's
//! [`helper_main`]. The child gets one window to read and nothing else: no
//! key, no settings, and it never touches the network.

use std::{
    ffi::OsString,
    io,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    ReadError,
    act::{self, ActError, ActRequest, Done},
    runner::{self, Limits, RunError},
    tree::Snapshot,
};

/// The argument that makes the program act as the reading child.
pub const HELPER_ARGUMENT: &str = "--evren-screen-helper";
/// The same for the child that does one action.
pub const ACT_ARGUMENT: &str = "--evren-screen-act";

const LIMITS: Limits = Limits {
    timeout: Duration::from_secs(10),
    max_answer: 512 * 1024,
};
/// Some programs answer a press only when the dialog it opened is closed; the
/// result is then unclear.
/// Includes the wait for the pointer to rest.
const ACT_TIMEOUT: Duration = act::REST_LIMIT.saturating_add(Duration::from_secs(15));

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

    /// Does one action; see [`crate::act`] for what `cancel` and `confirm` do.
    fn act(
        &self,
        _request: &ActRequest,
        _cancel: &AtomicBool,
        _confirm: &dyn Fn() -> bool,
    ) -> Result<Done, ActError> {
        Err(ActError::Unavailable)
    }
}

type MakeCommand = Arc<dyn Fn() -> io::Result<Command> + Send + Sync>;

/// Reads and acts through child processes.
pub struct ChildReader {
    command: MakeCommand,
    act_command: MakeCommand,
    limits: Limits,
    act_timeout: Duration,
}

fn own_command(argument: &'static str) -> MakeCommand {
    Arc::new(move || {
        if !crate::AVAILABLE || !CAN_BE_HELPER.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        runner::own_program(argument)
    })
}

impl ChildReader {
    /// This program, started again as the helper.
    pub fn system() -> Self {
        Self {
            command: own_command(HELPER_ARGUMENT),
            act_command: own_command(ACT_ARGUMENT),
            limits: LIMITS,
            act_timeout: ACT_TIMEOUT,
        }
    }

    /// Another child, for tests.
    pub fn with_command(
        command: Box<dyn Fn() -> io::Result<Command> + Send + Sync>,
        limits: Limits,
    ) -> Self {
        let command: MakeCommand = Arc::from(command);
        Self {
            act_command: Arc::clone(&command),
            command,
            act_timeout: limits.timeout,
            limits,
        }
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

    fn act(
        &self,
        request: &ActRequest,
        cancel: &AtomicBool,
        confirm: &dyn Fn() -> bool,
    ) -> Result<Done, ActError> {
        let command = (self.act_command)().map_err(|_| ActError::Unavailable)?;
        act::run(command, request, self.act_timeout, cancel, confirm)
    }
}

/// Call this first thing in `main`, with the arguments after the program name.
/// `Some` means this process was the helper: exit with that code at once.
pub fn helper_main(mut arguments: impl Iterator<Item = OsString>) -> Option<i32> {
    CAN_BE_HELPER.store(true, Ordering::Relaxed);
    match arguments.next()? {
        argument if argument == HELPER_ARGUMENT => Some(serve()),
        argument if argument == ACT_ARGUMENT => Some(serve_act()),
        _ => None,
    }
}

/// The child of one action: one line with the request, then `ready`, then the
/// parent's `go`, then one line with the answer.
#[cfg(windows)]
fn serve_act() -> i32 {
    use std::{
        io::{BufRead as _, Read as _, Write as _},
        path::Path,
        sync::mpsc,
        thread,
        time::Instant,
    };

    use evren_policy::screen::Elevation;

    use crate::{Desktop as _, MAX_TITLE_CHARS, uia, windows::SystemDesktop};

    const WALK_TIME: Duration = Duration::from_secs(7);
    const MAX_REQUEST_BYTES: u64 = 64 * 1024;

    thread::spawn(|| {
        thread::sleep(ACT_TIMEOUT + Duration::from_secs(5));
        std::process::exit(3);
    });
    let (lines, from_parent) = mpsc::channel();
    thread::spawn(move || {
        let mut stdin = io::stdin().lock().take(MAX_REQUEST_BYTES);
        for _ in 0..2 {
            let mut line = String::new();
            if stdin.read_line(&mut line).is_err() || lines.send(line).is_err() {
                return;
            }
        }
    });
    let Ok(Ok(request)) = from_parent
        .recv()
        .map(|line| serde_json::from_str::<ActRequest>(&line))
    else {
        return 2;
    };
    let unchanged = || {
        SystemDesktop.window(request.window).is_some_and(|window| {
            let title = window.title.chars().take(MAX_TITLE_CHARS);
            window.process == request.process
                && window.program == Path::new(&request.program)
                && window.elevation == Elevation::Normal
                && title.eq(request.title.chars())
        })
    };
    let say = |line: &str| {
        let mut out = io::stdout().lock();
        out.write_all(format!("{line}\n").as_bytes()).is_ok() && out.flush().is_ok()
    };
    let answer = (|| -> act::Answer {
        // Before the window is looked at, so that no check goes stale during the
        // wait; watching from here lets the user stop while it is read.
        let stop = uia::StopWatch::once_rested().ok_or(ActError::Stopped)?;
        let deadline = Instant::now() + WALK_TIME;
        if !unchanged() {
            return Err(ActError::Changed);
        }
        let prepared = uia::prepare(
            request.window,
            request.process,
            &request.title,
            &request.target,
            request.record,
            deadline,
        )?;
        if stop.taken_over() {
            return Err(ActError::Stopped);
        }
        if !say(act::READY) || from_parent.recv().ok().as_deref().map(str::trim) != Some(act::GO) {
            return Err(ActError::Stopped);
        }
        if !unchanged() {
            return Err(ActError::Changed);
        }
        prepared.perform(&request.action, &stop)
    })();
    match serde_json::to_string(&answer) {
        Ok(line) if say(&line) => 0,
        _ => 1,
    }
}

#[cfg(not(windows))]
fn serve_act() -> i32 {
    eprintln!("{}", ActError::Unavailable);
    2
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
