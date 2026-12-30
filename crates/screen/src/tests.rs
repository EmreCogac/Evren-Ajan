//! The policy checks around a read, with a fake desktop and reader.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use evren_policy::{
    audit::AuditLog,
    config::PolicyConfig,
    screen::{Elevation, ScreenControl},
};

use super::*;

const PROGRAM: &str = r"C:\Program Files\Kurum\evrak.exe";

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    windows: Vec<Window>,
    /// What the desktop holds once the reader has run.
    after_read: Option<Vec<Window>>,
    reads: usize,
    /// What the desktop holds when the child says it is ready.
    before_go: Option<Vec<Window>>,
    acted: usize,
}

impl Fake {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

impl Desktop for Fake {
    fn windows(&self) -> Vec<Window> {
        self.state().windows.clone()
    }

    fn window(&self, id: i64) -> Option<Window> {
        self.state().windows.iter().find(|w| w.id == id).cloned()
    }
}

impl Reader for Fake {
    fn read(&self, _request: &ReadRequest) -> Result<Snapshot, ReadError> {
        let mut state = self.state();
        state.reads += 1;
        if let Some(after) = state.after_read.take() {
            state.windows = after;
        }
        Ok(Snapshot::default())
    }

    fn act(
        &self,
        _request: &ActRequest,
        _cancel: &AtomicBool,
        confirm: &dyn Fn() -> bool,
    ) -> Result<Done, ActError> {
        // Taken in its own statement: an `if let` would keep the lock for the
        // whole block, which locks again.
        let windows = self.state().before_go.take();
        if let Some(windows) = windows {
            self.state().windows = windows;
        }
        if !confirm() {
            return Err(ActError::Changed);
        }
        self.state().acted += 1;
        Ok(Done::Sent)
    }
}

fn window(id: i64, program: &str, title: &str) -> Window {
    Window {
        id,
        process: 100 + u32::try_from(id).unwrap(),
        program: program.into(),
        elevation: Elevation::Normal,
        title: title.to_owned(),
    }
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!(
            "evren-screen-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn audit(&self) -> AuditLog {
        AuditLog::open(&self.0.join("audit.jsonl")).unwrap()
    }

    /// The helper on, with [`PROGRAM`] on the list.
    fn control(&self) -> ScreenControl {
        let control = ScreenControl::new(PolicyConfig::for_tests(None, false), self.0.clone())
            .with_folder_listing(|_| Some(Vec::new()));
        control.set_enabled(true, &self.audit()).unwrap();
        control.add(Path::new(PROGRAM), &self.audit()).unwrap();
        control
    }

    fn screen(&self, fake: &Fake) -> Screen {
        Screen::new(
            self.control(),
            Box::new(fake.clone()),
            Box::new(fake.clone()),
        )
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fake(windows: Vec<Window>) -> Fake {
    let fake = Fake::default();
    fake.state().windows = windows;
    fake
}

#[test]
fn only_windows_of_allowed_programs_are_offered() {
    let data = TempDir::new();
    let mut elevated = window(3, PROGRAM, "yönetici");
    elevated.elevation = Elevation::Elevated;
    let mut unknown = window(4, PROGRAM, "bilinmeyen");
    unknown.elevation = Elevation::Unknown;
    let desktop = fake(vec![
        window(1, PROGRAM, "Evrak"),
        window(2, r"C:\Program Files\Başka\baska.exe", "başka"),
        elevated,
        unknown,
        window(5, r"C:\Program Files\Google\Chrome\chrome.exe", "banka"),
        window(6, r"C:\Users\x\Downloads\evrak.exe", "indirilen"),
    ]);
    let screen = data.screen(&desktop);

    let offered = screen.windows().unwrap();

    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].id(), 1);
    assert_eq!(offered[0].program(), "evrak.exe");
    assert_eq!(offered[0].title(), "Evrak");
    for id in 2..=7 {
        assert_eq!(screen.target(id).err(), Some(ReadError::NoSuchWindow));
    }
}

#[test]
fn a_very_long_title_is_cut() {
    let data = TempDir::new();
    let desktop = fake(vec![window(1, PROGRAM, &"ş".repeat(5000))]);
    let offered = data.screen(&desktop).windows().unwrap();
    assert_eq!(offered[0].title().chars().count(), MAX_TITLE_CHARS);
}

#[test]
fn switched_off_nothing_is_listed_or_read() {
    let data = TempDir::new();
    let desktop = fake(vec![window(1, PROGRAM, "Evrak")]);
    let screen = data.screen(&desktop);
    let target = screen.target(1).unwrap();
    data.control().set_enabled(false, &data.audit()).unwrap();

    assert!(!screen.enabled());
    assert_eq!(screen.windows().err(), Some(ReadError::Off));
    assert_eq!(screen.read(&target).err(), Some(ReadError::Off));
    assert_eq!(desktop.state().reads, 0);
}

#[test]
fn a_window_that_differs_before_the_read_is_not_read() {
    let data = TempDir::new();
    let desktop = fake(vec![window(1, PROGRAM, "Ali Veli")]);
    let screen = data.screen(&desktop);
    let target = screen.target(1).unwrap();

    desktop.state().windows[0].title = "Başka kayıt".to_owned();
    assert_eq!(screen.read(&target).err(), Some(ReadError::Changed));
    desktop.state().windows.clear();
    assert_eq!(screen.read(&target).err(), Some(ReadError::NoSuchWindow));
    assert_eq!(desktop.state().reads, 0);
}

#[test]
fn a_result_is_dropped_when_the_window_changed_during_the_read() {
    let other_process = |mut w: Window| {
        w.process += 1;
        w
    };
    for after in [
        Vec::new(),
        vec![other_process(window(1, PROGRAM, "Evrak"))],
        vec![window(1, r"C:\Program Files\Başka\baska.exe", "Evrak")],
    ] {
        let data = TempDir::new();
        let desktop = fake(vec![window(1, PROGRAM, "Evrak")]);
        desktop.state().after_read = Some(after);
        let screen = data.screen(&desktop);
        let target = screen.target(1).unwrap();
        assert_eq!(screen.read(&target).err(), Some(ReadError::Changed));
        assert_eq!(desktop.state().reads, 1);
    }
    let data = TempDir::new();
    let desktop = fake(vec![window(1, PROGRAM, "Evrak")]);
    let screen = data.screen(&desktop);
    let target = screen.target(1).unwrap();
    assert!(screen.read(&target).is_ok());
}

/// Ends the whole test program if a test is still waiting after a minute, as
/// a deadlock would otherwise run until CI gives up. Keep the value alive for
/// as long as the test runs.
fn time_limit() -> mpsc::Sender<()> {
    let (done, waiting) = mpsc::channel();
    let test = thread::current().name().unwrap_or("test").to_owned();
    thread::spawn(move || {
        if waiting.recv_timeout(Duration::from_secs(60)) == Err(RecvTimeoutError::Timeout) {
            eprintln!("{test}: did not end in time");
            std::process::exit(101);
        }
    });
    done
}

fn press(screen: &Screen, target: &Target) -> Result<Done, ActError> {
    let element = Described {
        role: Role::Button,
        name: "Tamam".to_owned(),
        position: 1,
        depth: 1,
    };
    screen.act(target, &element, 0, &Action::Press, &AtomicBool::new(false))
}

#[test]
fn an_action_needs_the_switch_the_list_and_the_same_window() {
    let _limit = time_limit();
    let data = TempDir::new();
    let desktop = fake(vec![window(1, PROGRAM, "Evrak")]);
    let screen = data.screen(&desktop);
    let target = screen.target(1).unwrap();
    assert_eq!(press(&screen, &target), Ok(Done::Sent));

    desktop.state().windows[0].title = "Başka".to_owned();
    assert_eq!(press(&screen, &target), Err(ActError::Changed));
    desktop.state().windows[0].title = "Evrak".to_owned();
    data.control()
        .remove(Path::new(PROGRAM), &data.audit())
        .unwrap();
    assert_eq!(press(&screen, &target), Err(ActError::Changed));
    data.control()
        .add(Path::new(PROGRAM), &data.audit())
        .unwrap();
    data.control().set_enabled(false, &data.audit()).unwrap();
    assert_eq!(press(&screen, &target), Err(ActError::Off));
    assert_eq!(desktop.state().acted, 1);
}

#[test]
fn what_changes_while_the_child_reads_stops_the_action() {
    let _limit = time_limit();
    let mut elevated = window(1, PROGRAM, "Evrak");
    elevated.elevation = Elevation::Elevated;
    for after in [
        Vec::new(),
        vec![window(1, PROGRAM, "Silinecek kayıt")],
        vec![window(1, r"C:\Program Files\Başka\baska.exe", "Evrak")],
        vec![elevated],
    ] {
        let data = TempDir::new();
        let desktop = fake(vec![window(1, PROGRAM, "Evrak")]);
        let screen = data.screen(&desktop);
        let target = screen.target(1).unwrap();
        desktop.state().before_go = Some(after);
        assert_eq!(press(&screen, &target), Err(ActError::Changed));
        assert_eq!(desktop.state().acted, 0);
    }
}
