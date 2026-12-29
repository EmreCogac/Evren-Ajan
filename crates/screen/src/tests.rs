//! The policy checks around a read, with a fake desktop and reader.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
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
