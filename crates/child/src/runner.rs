//! Runs one request in a child process that can be killed.
//!
//! For work that may hang, crash or be fed hostile input. The child gets the
//! request on stdin and answers on stdout; it is killed when it takes too long
//! or says too much. Nothing here knows what the work is, and everything that
//! comes back is untrusted bytes.

use std::{
    env,
    io::{self, Read, Write},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use thiserror::Error;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// From the start of the child until its answer is complete.
    pub timeout: Duration,
    pub max_answer: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum RunError {
    #[error("Yardımcı süreç başlatılamadı.")]
    Start,
    #[error("Yardımcı süreç süresinde yanıt vermedi.")]
    TimedOut,
    #[error("Yardımcı sürecin yanıtı çok büyük.")]
    TooLarge,
    /// It ended with an error, or its output could not be read.
    #[error("Yardımcı süreç beklenmedik biçimde kapandı.")]
    Crashed,
}

/// A command that runs this program again with `argument`: by its full path,
/// without a shell or a window, and with an almost empty environment.
pub fn own_program(argument: &str) -> io::Result<Command> {
    let program = env::current_exe()?;
    let mut command = Command::new(&program);
    command.arg(argument).env_clear();
    if let Some(folder) = program.parent() {
        command.current_dir(folder);
    }
    // Windows needs it to load system libraries.
    if let Some(root) = env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(command)
}

/// Kills the child however the run ends.
struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Sends `request` to the child and returns what it wrote. Blocks for at most
/// about `limits.timeout`.
pub fn run(mut command: Command, request: &[u8], limits: Limits) -> Result<Vec<u8>, RunError> {
    let deadline = Instant::now() + limits.timeout;
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| RunError::Start)?;
    let mut child = Guard(child);
    let mut stdin = child.0.stdin.take().ok_or(RunError::Start)?;
    let stdout = child.0.stdout.take().ok_or(RunError::Start)?;

    // On threads, so that a child that neither reads nor writes blocks nobody.
    // Neither is joined: they end when the pipes close.
    let request = request.to_vec();
    thread::spawn(move || {
        let _ = stdin.write_all(&request);
    });
    let (sender, receiver) = mpsc::channel();
    let max = limits.max_answer;
    thread::spawn(move || {
        let mut answer = Vec::new();
        let read = stdout.take(max as u64 + 1).read_to_end(&mut answer);
        let _ = sender.send(read.map(|_| answer));
    });

    let answer = match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(answer)) => answer,
        Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => return Err(RunError::Crashed),
        Err(RecvTimeoutError::Timeout) => return Err(RunError::TimedOut),
    };
    if answer.len() > max {
        return Err(RunError::TooLarge);
    }
    if wait_until(&mut child.0, deadline)?.success() {
        Ok(answer)
    } else {
        Err(RunError::Crashed)
    }
}

/// A child can close its output and stay alive.
fn wait_until(child: &mut Child, deadline: Instant) -> Result<ExitStatus, RunError> {
    loop {
        if let Some(status) = child.try_wait().map_err(|_| RunError::Crashed)? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(RunError::TimedOut);
        }
        thread::sleep(Duration::from_millis(5));
    }
}
