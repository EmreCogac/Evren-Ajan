//! The process runner and the child reader against a child that misbehaves.
//! This test program is that child too, so it has its own `main`.

use std::{
    env,
    io::{self, Read, Write},
    process::{self, Command},
    thread,
    time::{Duration, Instant},
};

use evren_screen::{
    ChildReader, ReadError, ReadRequest, Reader,
    runner::{self, Limits, RunError},
};

const CHILD: &str = "--fake-child";
const LIMITS: Limits = Limits {
    timeout: Duration::from_secs(20),
    max_answer: 64 * 1024,
};
/// For children that never finish.
const SHORT: Duration = Duration::from_secs(2);

fn element(depth: u32, role: &str, name: &str, value: &str, password: bool) -> String {
    format!(
        r#"{{"depth":{depth},"role":"{role}","name":"{name}","value":{value},"password":{password},
            "states":{{"disabled":false,"checked":null,"selected":false,"expanded":null}}}}"#
    )
}

fn answer(elements: &str) -> String {
    format!(r#"{{"read":{{"elements":[{elements}],"cut":false,"foreign":false}}}}"#)
}

fn child(mode: &str) -> ! {
    let mut request = String::new();
    io::stdin().read_to_string(&mut request).unwrap();
    let mut out = io::stdout();
    let mut say = |text: &str| {
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    };
    match mode {
        "echo" => say(&request),
        "hang" => thread::sleep(Duration::from_secs(60)),
        "crash" => process::abort(),
        "fail" => {
            say(&answer(""));
            process::exit(1);
        }
        "flood" => loop {
            say(&"x".repeat(4096));
        },
        "good" => say(&answer(&element(0, "Edit", "Ad", r#""Ali""#, false))),
        "gone" => say(r#""gone""#),
        "garbage" => say("merhaba"),
        "unknown_field" => say(r#"{"read":{"elements":[],"cut":false,"foreign":false,"x":1}}"#),
        "unknown_role" => say(&answer(&element(0, "Sistem", "a", "null", false))),
        "password_value" => say(&answer(&element(0, "Edit", "a", r#""gizli""#, true))),
        "too_deep" => say(&answer(&element(200, "Edit", "a", "null", false))),
        "long_name" => say(&answer(&element(
            0,
            "Edit",
            &"a".repeat(5000),
            "null",
            false,
        ))),
        _ => {}
    }
    process::exit(0);
}

fn fake(mode: &str) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command.args([CHILD, mode]);
    command
}

fn run(mode: &str, timeout: Duration) -> Result<Vec<u8>, RunError> {
    runner::run(fake(mode), b"istek", Limits { timeout, ..LIMITS })
}

fn read(mode: &'static str) -> Result<usize, ReadError> {
    let timeout = if mode == "hang" {
        SHORT
    } else {
        LIMITS.timeout
    };
    let reader = ChildReader::with_command(
        Box::new(move || Ok(fake(mode))),
        Limits { timeout, ..LIMITS },
    );
    let request = ReadRequest {
        window: 1,
        process: 2,
        program: r"C:\Program Files\x\y.exe".to_owned(),
    };
    reader
        .read(&request)
        .map(|snapshot| snapshot.elements.len())
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if let [first, mode] = arguments.as_slice()
        && first == CHILD
    {
        child(mode);
    }

    assert_eq!(run("echo", LIMITS.timeout).unwrap(), b"istek");
    let started = Instant::now();
    assert_eq!(run("hang", SHORT), Err(RunError::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(run("crash", LIMITS.timeout), Err(RunError::Crashed));
    assert_eq!(run("fail", LIMITS.timeout), Err(RunError::Crashed));
    assert_eq!(run("flood", LIMITS.timeout), Err(RunError::TooLarge));
    assert_eq!(
        runner::run(Command::new("evren-no-such-program"), b"", LIMITS),
        Err(RunError::Start)
    );

    assert_eq!(read("good"), Ok(1));
    assert_eq!(read("gone"), Err(ReadError::Changed));
    assert_eq!(read("hang"), Err(ReadError::TimedOut));
    for mode in [
        "crash",
        "fail",
        "flood",
        "garbage",
        "unknown_field",
        "unknown_role",
        "password_value",
        "too_deep",
        "long_name",
    ] {
        assert_eq!(read(mode), Err(ReadError::Failed), "{mode}");
    }

    let own = runner::own_program("--x").unwrap();
    assert_eq!(own.get_program(), env::current_exe().unwrap().as_os_str());
    assert_eq!(own.get_args().collect::<Vec<_>>(), ["--x"]);
    let kept: Vec<_> = own.get_envs().map(|(name, _)| name.to_owned()).collect();
    assert!(kept.iter().all(|name| name == "SystemRoot"), "{kept:?}");

    // Without `helper_main` in this program, no child of it is started.
    let request = ReadRequest {
        window: 1,
        process: 2,
        program: String::new(),
    };
    assert_eq!(
        ChildReader::system().read(&request).err(),
        Some(ReadError::Unavailable)
    );
    println!("runner: ok");
}
