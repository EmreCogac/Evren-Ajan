//! The parent's side of an action against a child that misbehaves. This test
//! program is that child too, so it has its own `main`. The child leaves a
//! mark in a file where the real one would act.

use std::{
    env, fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    process::{self, Command},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use evren_screen::{
    ActError, ActRequest, Action, ChildReader, Described, Done, Reader, Role, runner::Limits,
};

const CHILD: &str = "--fake-act-child";

fn say(line: &str) {
    let mut out = io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn line() -> String {
    let mut line = String::new();
    let _ = io::stdin().lock().read_line(&mut line);
    line.trim().to_owned()
}

/// Says `ready` and waits for the word. Leaves the mark only if it came.
fn ready_then_act(mark: &Path) {
    say("ready");
    if line() != "go" {
        process::exit(0);
    }
    fs::write(mark, "acted").unwrap();
}

fn child(mode: &str, mark: &Path) -> ! {
    line();
    let sent = r#"{"Ok":"sent"}"#;
    match mode {
        "good" => {
            ready_then_act(mark);
            say(sent);
        }
        "slow" => {
            thread::sleep(Duration::from_secs(8));
            ready_then_act(mark);
            say(sent);
        }
        "crash_before" => process::abort(),
        "crash_after" => {
            ready_then_act(mark);
            process::abort();
        }
        "hang_before" => thread::sleep(Duration::from_secs(60)),
        "hang_after" => {
            ready_then_act(mark);
            thread::sleep(Duration::from_secs(60));
        }
        "garbage_before" => say("merhaba"),
        "garbage_after" => {
            ready_then_act(mark);
            say("merhaba");
        }
        "claims_without_asking" => say(sent),
        "refuses" => say(r#"{"Err":"missing"}"#),
        "flood" => say(&"x".repeat(100_000)),
        _ => {}
    }
    process::exit(0);
}

struct Run {
    result: Result<Done, ActError>,
    acted: bool,
    took: Duration,
}

fn run(mode: &'static str, confirm: bool, cancel_after: Option<Duration>) -> Run {
    let mark: PathBuf = env::temp_dir().join(format!("evren-act-{}-{mode}", process::id()));
    let _ = fs::remove_file(&mark);
    let timeout = if mode.starts_with("hang") {
        Duration::from_secs(3)
    } else {
        Duration::from_secs(20)
    };
    let child_mark = mark.clone();
    let reader = ChildReader::with_command(
        Box::new(move || {
            let mut command = Command::new(env::current_exe()?);
            command.args([CHILD, mode]).arg(&child_mark);
            Ok(command)
        }),
        Limits {
            timeout,
            max_answer: 1024,
        },
    );
    let request = ActRequest {
        window: 1,
        process: 2,
        program: r"C:\Program Files\x\y.exe".to_owned(),
        title: "p".to_owned(),
        target: Described {
            role: Role::Button,
            name: "Tamam".to_owned(),
            position: 1,
            depth: 1,
        },
        action: Action::Press,
        record: 0,
    };
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let result = thread::scope(|scope| {
        if cancel_after == Some(Duration::ZERO) {
            cancel.store(true, Ordering::SeqCst);
        } else if let Some(after) = cancel_after {
            let cancel = &cancel;
            scope.spawn(move || {
                thread::sleep(after);
                cancel.store(true, Ordering::SeqCst);
            });
        }
        reader.act(&request, &cancel, &|| confirm)
    });
    let took = started.elapsed();
    // A child told nothing must not act later either.
    thread::sleep(Duration::from_millis(200));
    let acted = mark.exists();
    let _ = fs::remove_file(&mark);
    Run {
        result,
        acted,
        took,
    }
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if let [first, mode, mark] = arguments.as_slice()
        && first == CHILD
    {
        child(mode, Path::new(mark));
    }
    // A wait that never ends must fail the run, not hold CI.
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(120));
        eprintln!("act: did not end in time");
        process::exit(101);
    });

    let good = run("good", true, None);
    assert_eq!((good.result, good.acted), (Ok(Done::Sent), true));

    let denied = run("good", false, None);
    assert_eq!(
        (denied.result, denied.acted),
        (Err(ActError::Changed), false)
    );

    let stopped = run("slow", true, Some(Duration::from_millis(300)));
    assert_eq!(
        (stopped.result, stopped.acted),
        (Err(ActError::Stopped), false)
    );
    assert!(stopped.took < Duration::from_secs(6), "{:?}", stopped.took);

    // Stopped before anything was started.
    let early = run("good", true, Some(Duration::ZERO));
    assert_eq!((early.result, early.acted), (Err(ActError::Stopped), false));

    for (mode, expected, acted) in [
        ("crash_before", ActError::Failed, false),
        ("hang_before", ActError::Failed, false),
        ("garbage_before", ActError::Failed, false),
        ("claims_without_asking", ActError::Failed, false),
        ("flood", ActError::Failed, false),
        ("refuses", ActError::Missing, false),
        ("crash_after", ActError::Unclear, true),
        ("hang_after", ActError::Unclear, true),
        ("garbage_after", ActError::Unclear, true),
    ] {
        let run = run(mode, true, None);
        assert_eq!((run.result, run.acted), (Err(expected), acted), "{mode}");
        assert!(run.took < Duration::from_secs(30), "{mode}");
    }
    println!("act: ok");
}
