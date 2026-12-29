use super::*;

use std::process;

const APP: &str = r"C:\Program Files\Kurum\Kayit.exe";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let real = fs::canonicalize(std::env::temp_dir()).unwrap();
        let real = real.to_string_lossy();
        let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
        let path = Path::new(real).join(format!("evren-screen-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn audit(&self) -> AuditLog {
        AuditLog::open(&self.0.join("audit.jsonl")).unwrap()
    }

    fn log(&self) -> String {
        fs::read_to_string(self.0.join("audit.jsonl")).unwrap_or_default()
    }

    fn write(&self, name: &str, contents: &str) {
        let path = self.0.join(name);
        fs::write(&path, contents).unwrap();
        #[cfg(unix)]
        fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    }

    fn list(&self, programs: &[&str]) {
        let entries: String = programs.iter().map(|p| format!("'{p}',")).collect();
        self.write(LIST_FILE, &format!("programs = [{entries}]"));
    }

    fn control(&self, policy: &str) -> ScreenControl {
        let mut control = ScreenControl::new(PolicyConfig::from_toml(policy), self.0.clone());
        control.list_folder = |_| Some(vec!["Kayit.exe".to_owned()]);
        control
    }

    /// Turned on by the user, with `programs` on the list.
    fn enabled(&self, policy: &str, programs: &[&str]) -> ScreenControl {
        self.write("settings.toml", "screen = true");
        self.list(programs);
        self.control(policy)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check(control: &ScreenControl, path: &str) -> Result<Allowed, Refusal> {
    control.check(&ProgramFacts {
        path: Path::new(path),
        elevation: Elevation::Normal,
    })
}

#[test]
fn off_by_default_and_until_the_user_turns_it_on() {
    let dir = Dir::new("default");
    dir.list(&[APP]);
    for policy in ["", "screen = 'allow'"] {
        let control = dir.control(policy);
        let state = control.state();
        assert!(!state.enabled && !state.locked);
        assert_eq!(check(&control, APP), Err(Refusal::Off));
    }
    let control = dir.control("");
    let state = control.set_enabled(true, &dir.audit()).unwrap();
    assert!(state.enabled && !state.locked);
    assert_eq!(check(&control, APP).unwrap().path(), APP);

    // Another window turns it off: the next call sees it.
    dir.control("").set_enabled(false, &dir.audit()).unwrap();
    assert_eq!(check(&control, APP), Err(Refusal::Off));
}

#[test]
fn the_administrator_lock_wins() {
    let dir = Dir::new("lock");
    for policy in [
        "screen = 'off'",
        "screen = 'on'",
        "screen = true",
        "screen = { allow = {} }",
        "screen = 'allow'\nunknown = 1",
        "screen_programs = 'C:\\x.exe'",
        "screen_programs = ['chrome.exe']",
        r"screen_programs = ['\\server\share\a.exe']",
        "mode = [",
    ] {
        let control = dir.enabled(policy, &[APP]);
        let state = control.state();
        assert!(!state.enabled && state.locked, "{policy}");
        assert!(!state.explanation.is_empty());
        assert_eq!(check(&control, APP), Err(Refusal::Off), "{policy}");
        for on in [true, false] {
            assert!(
                matches!(
                    control.set_enabled(on, &dir.audit()),
                    Err(ScreenError::Locked(text)) if text == state.explanation
                ),
                "{policy}"
            );
        }
        assert!(
            matches!(
                control.add(Path::new(APP), &dir.audit()),
                Err(ScreenError::Locked(_))
            ),
            "{policy}"
        );
        // Taking a program off only narrows, so it stays possible.
        control.remove(Path::new(APP), &dir.audit()).unwrap();
        assert!(control.programs().is_empty());
    }
}

#[test]
fn broken_settings_or_list_files_mean_nothing_is_allowed() {
    let dir = Dir::new("broken");
    let control = dir.enabled("", &[APP]);
    assert!(check(&control, APP).is_ok());
    for settings in ["screen = 'true'", "screen = tr", "screen = true\nx = 1", ""] {
        dir.write("settings.toml", settings);
        assert!(!control.state().enabled, "{settings}");
        assert_eq!(check(&control, APP), Err(Refusal::Off));
    }
    dir.write("settings.toml", "screen = true");
    let entry = format!("'{APP}'");
    let too_many = format!(
        "programs = [{}]",
        format!("{entry},").repeat(MAX_PROGRAMS + 1)
    );
    let too_big = format!("programs = [{entry}]\n#{}", "x".repeat(64 * 1024));
    for list in [
        "programs = [",
        "programs = 1",
        &format!("programs = [{entry}, 7]"),
        &format!("programs = [{entry}, 'Kayit.exe']"),
        &format!("programs = [{entry}]\nextra = 1"),
        &too_many,
        &too_big,
    ] {
        dir.write(LIST_FILE, list);
        assert_eq!(check(&control, APP), Err(Refusal::NotOnList));
        assert!(control.programs().is_empty());
    }
    fs::remove_file(dir.0.join(LIST_FILE)).unwrap();
    fs::create_dir(dir.0.join(LIST_FILE)).unwrap();
    assert_eq!(check(&control, APP), Err(Refusal::NotOnList));
    assert!(matches!(
        control.add(Path::new(APP), &dir.audit()),
        Err(ScreenError::Save(_))
    ));
    assert!(dir.log().contains(r#""outcome":"failed""#));

    // A relative folder is never read or written.
    let relative = ScreenControl::new(PolicyConfig::from_toml(""), PathBuf::from("data"));
    assert!(!relative.state().enabled);
    assert!(relative.programs().is_empty());
}

#[test]
fn one_program_has_one_spelling() {
    let same = ProgramPath::parse(APP).unwrap();
    for path in [
        r"c:\PROGRAM FILES\kurum\KAYIT.EXE",
        "C:/Program Files/Kurum/Kayit.exe",
        r"\\?\C:\Program Files\Kurum\Kayit.exe",
        "//?/c:/program files/kurum/kayit.exe",
    ] {
        assert_eq!(ProgramPath::parse(path).as_ref(), Some(&same), "{path}");
    }
    // Only ASCII case is folded.
    assert_ne!(
        ProgramPath::parse(r"C:\Program Files\İş\a.exe"),
        ProgramPath::parse(r"C:\Program Files\iş\a.exe")
    );
}

#[test]
fn ambiguous_paths_are_refused() {
    let dir = Dir::new("hostile");
    let control = dir.enabled("", &[APP]);
    let long = format!(r"C:\Program Files\{}\a.exe", "a".repeat(MAX_PATH_BYTES));
    for path in [
        "",
        "Kayit.exe",
        r"Program Files\Kurum\Kayit.exe",
        r"\Program Files\Kurum\Kayit.exe",
        r"C:Kayit.exe",
        r"\\server\share\Kayit.exe",
        r"\\?\UNC\server\share\Kayit.exe",
        r"\\.\C:\Program Files\Kurum\Kayit.exe",
        r"\\?\GLOBALROOT\Device\a.exe",
        r"\??\C:\Program Files\Kurum\Kayit.exe",
        r"\\?\\\?\C:\Program Files\Kurum\Kayit.exe",
        "/usr/bin/kayit.exe",
        r"C:\Program Files\Kurum\..\Kurum\Kayit.exe",
        r"C:\Program Files\.\Kurum\Kayit.exe",
        r"C:\Program Files\\Kurum\Kayit.exe",
        r"C:\Program Files\Kurum\Kayit.exe\",
        r"C:\Program Files\Kurum.\Kayit.exe",
        r"C:\Program Files\Kurum \Kayit.exe",
        r"C:\Program Files\Kurum\Kayit.exe.",
        r"C:\Program Files\Kurum\Kayit.exe ",
        r"C:\Program Files\Kurum\Kayit.exe::$DATA",
        r"C:\Program Files\Kurum\Kayit.exe:x.exe",
        r"C:\PROGRA~1\Kurum\Kayit.exe",
        r"C:\Program Files\Kurum\KAYIT~1.EXE",
        r"C:\Program Files\CON\Kayit.exe",
        r"C:\Program Files\Kurum\nul.exe",
        r"C:\Program Files\Kurum\com1.exe",
        "C:\\Program Files\\Kurum\\Kayit\0.exe",
        "C:\\Program Files\\Kurum\\\u{202e}Kayit.exe",
        r"C:\Program Files\Kurum\Kayit?.exe",
        r"C:\Program Files\Kurum\Kayit.cmd",
        r"C:\Program Files\Kurum\Kayit",
        &long,
    ] {
        assert_eq!(check(&control, path), Err(Refusal::UnclearPath), "{path:?}");
        assert!(
            control.add(Path::new(path), &dir.audit()).is_err(),
            "{path:?}"
        );
    }
    assert_eq!(control.programs(), [APP]);
    // A tilde that cannot be a short name is fine.
    assert!(ProgramPath::parse(r"C:\Program Files\Kurum~Yeni Surum\a.exe").is_some());
}

#[test]
fn folders_a_user_can_write_to_are_refused() {
    let dir = Dir::new("writable");
    for path in [
        r"C:\Users\ali\Downloads\Kayit.exe",
        r"C:\Users\ali\AppData\Local\Temp\Kayit.exe",
        r"C:\Users\ali\AppData\Local\Programs\Kurum\Kayit.exe",
        r"C:\ProgramData\Kurum\Kayit.exe",
        r"C:\Kurum\Kayit.exe",
        r"C:\Program Files.old\Kayit.exe",
        r"C:\Program Files\Kayit.exe",
        r"D:\Program Files\Kurum\Kayit.exe",
        r"C:\Temp\Program Files\Kurum\Kayit.exe",
    ] {
        let control = dir.enabled("", &[path]);
        assert_eq!(
            check(&control, path),
            Err(Refusal::UnprotectedFolder),
            "{path}"
        );
        assert!(control.add(Path::new(path), &dir.audit()).is_err());
    }
    let control = dir.enabled("", &[r"C:\Program Files (x86)\Kurum\Kayit.exe"]);
    assert!(check(&control, r"C:\Program Files (x86)\Kurum\Kayit.exe").is_ok());
}

#[test]
fn banned_programs_stay_banned_whatever_the_lists_say() {
    use Refusal::*;

    let dir = Dir::new("banned");
    let banned = [
        (
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            Browser,
        ),
        (r"C:\Program Files\Kurum\CHROME.EXE", Browser),
        // Renamed, but still in the browser's folder.
        (
            r"C:\Program Files\Google\Chrome\Application\kayit.exe",
            Browser,
        ),
        (
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            Browser,
        ),
        (r"C:\Program Files\Mozilla Firefox\a.exe", Browser),
        (r"C:\Program Files\Kurum\firefox.exe", Browser),
        (r"C:\Program Files\Kurum\msedgewebview2.exe", Browser),
        (
            r"C:\Program Files\WindowsApps\Mozilla.Firefox_1_x64\a.exe",
            Browser,
        ),
        (r"C:\Users\ali\Desktop\Tor Browser\a.exe", Browser),
        (
            r"C:\Program Files\KeePass Password Safe 2\a.exe",
            PasswordManager,
        ),
        (r"C:\Program Files\Kurum\1Password.exe", PasswordManager),
        (r"C:\Program Files\Bitwarden\a.exe", PasswordManager),
        (r"C:\Windows\System32\cmd.exe", SystemTool),
        (r"C:\Windows\System32\consent.exe", SystemTool),
        (r"C:\Windows\System32\CredentialUIBroker.exe", SystemTool),
        (
            r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe",
            SystemTool,
        ),
        (r"C:\Windows\System32\Taskmgr.exe", SystemTool),
        (r"C:\Windows\regedit.exe", SystemTool),
        (r"C:\Windows\explorer.exe", SystemTool),
        (r"C:\Windows\System32\notepad.exe", SystemTool),
        (r"C:\Program Files\PowerShell\7\pwsh.exe", SystemTool),
        (r"C:\Program Files\Git\usr\bin\mintty.exe", SystemTool),
        (r"C:\Program Files\Kurum\WindowsTerminal.exe", SystemTool),
        (r"C:\Program Files\Python312\python3.12.exe", SystemTool),
        (r"C:\Windows\System32\mstsc.exe", RemoteDesktop),
        (r"C:\Program Files\TeamViewer\a.exe", RemoteDesktop),
        (r"C:\Program Files\Kurum\AnyDesk.exe", RemoteDesktop),
        (r"C:\Program Files\Evren Ajan\a.exe", OwnProgram),
        (r"C:\Program Files\Kurum\evren-ajan-app.exe", OwnProgram),
    ];
    for (path, refusal) in banned {
        // On the user's list, and vouched for by the administrator.
        for policy in [String::new(), format!("screen_programs = ['{path}']")] {
            let control = dir.enabled(&policy, &[path]);
            assert_eq!(check(&control, path), Err(refusal), "{path}");
            assert!(
                matches!(
                    control.add(Path::new(path), &dir.audit()),
                    Err(ScreenError::Refused(r)) if r == refusal
                ),
                "{path}"
            );
        }
    }
}

#[test]
fn the_running_program_is_refused_under_any_name() {
    let dir = Dir::new("own");
    let mut control = dir.enabled("", &[APP]);
    control.own_program = ProgramPath::parse(r"c:\program files\kurum\yardimci.exe");
    assert_eq!(check(&control, APP), Err(Refusal::OwnProgram));
}

#[test]
fn a_renamed_browser_is_seen_by_its_engine() {
    let dir = Dir::new("engine");
    let mut control = dir.enabled("", &[APP]);
    for file in ["chrome.dll", "MSEDGE.DLL", "xul.dll", "opera_browser.dll"] {
        // A function pointer cannot capture, so build a real folder.
        let folder = dir.0.join(file);
        fs::create_dir_all(folder.join("120.0.1")).unwrap();
        fs::write(folder.join("120.0.1").join(file), b"").unwrap();
        let names = list_folder(folder.to_str().unwrap()).unwrap();
        assert!(names.iter().any(|name| name == file), "{names:?}");
    }
    control.list_folder = |_| Some(vec!["Kayit.exe".into(), "XUL.dll".into()]);
    assert_eq!(check(&control, APP), Err(Refusal::Browser));
    // A folder that cannot be looked at is not trusted.
    control.list_folder = |_| None;
    assert_eq!(check(&control, APP), Err(Refusal::UnclearPath));
    assert_eq!(list_folder(dir.0.join("absent").to_str().unwrap()), None);
}

#[test]
fn only_normal_processes_are_allowed() {
    let dir = Dir::new("elevation");
    let control = dir.enabled("", &[APP]);
    for (elevation, refusal) in [
        (Elevation::Elevated, Refusal::Elevated),
        (Elevation::Unknown, Refusal::UnknownElevation),
    ] {
        let facts = ProgramFacts {
            path: Path::new(APP),
            elevation,
        };
        assert_eq!(control.check(&facts), Err(refusal));
    }
}

#[test]
fn the_administrator_can_limit_the_list() {
    let dir = Dir::new("limit");
    let other = r"C:\Program Files\Kurum\Diger.exe";
    let outside = r"C:\Kurum\Kayit.exe";
    let policy = format!(r"screen_programs = ['{outside}', 'c:\program files\kurum\kayit.exe']");
    let control = dir.enabled(&policy, &[APP, other, outside]);
    assert!(check(&control, APP).is_ok());
    // Listed by the administrator, so the folder rule does not apply.
    assert!(check(&control, outside).is_ok());
    assert_eq!(check(&control, other), Err(Refusal::NotAllowedByAdmin));
    let none = dir.enabled("screen_programs = []", &[APP]);
    assert_eq!(check(&none, APP), Err(Refusal::NotAllowedByAdmin));
    // The user still has to choose: the administrator's list adds nothing.
    let unchosen = dir.enabled(&policy, &[]);
    assert_eq!(check(&unchosen, APP), Err(Refusal::NotOnList));
}

#[test]
fn programs_are_added_removed_and_logged_without_folders() {
    let dir = Dir::new("changes");
    let audit = dir.audit();
    let control = dir.control("");
    let path = r"C:\Program Files\Ali Veli\Kayit.exe";
    control.set_enabled(true, &audit).unwrap();
    control.add(Path::new(path), &audit).unwrap();
    control
        .add(Path::new("c:/program files/ali veli/kayit.exe"), &audit)
        .unwrap();
    assert_eq!(control.programs(), [path]);
    assert!(check(&control, path).is_ok());
    control.remove(Path::new(path), &audit).unwrap();
    assert_eq!(check(&control, path), Err(Refusal::NotOnList));
    // Nothing to remove, nothing to log.
    let before = dir.log();
    control.remove(Path::new(path), &audit).unwrap();
    assert_eq!(dir.log(), before);
    control.set_enabled(false, &audit).unwrap();

    let log = dir.log();
    for tool in ["screen_on", "screen_add", "screen_remove", "screen_off"] {
        assert!(log.contains(tool), "{tool}");
    }
    assert!(log.contains("Kayit.exe"));
    assert!(
        !log.contains("Ali") && !log.contains("Program Files"),
        "{log}"
    );
}

#[test]
fn the_list_has_a_limit() {
    let dir = Dir::new("full");
    let audit = dir.audit();
    let paths: Vec<String> = (0..MAX_PROGRAMS)
        .map(|n| format!(r"C:\Program Files\Kurum\p{n}.exe"))
        .collect();
    let control = dir.enabled("", &paths.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(matches!(
        control.add(Path::new(APP), &audit),
        Err(ScreenError::ListFull)
    ));
    control.add(Path::new(&paths[0]), &audit).unwrap();
    assert_eq!(control.programs(), paths);
}

#[cfg(feature = "test-util")]
#[test]
fn nothing_is_widened_without_a_record_but_it_can_always_be_narrowed() {
    let dir = Dir::new("unlogged");
    dir.write("audit.jsonl", "");
    let audit = AuditLog::unwritable(&dir.0.join("audit.jsonl")).unwrap();
    let control = dir.control("");
    assert!(matches!(
        control.set_enabled(true, &audit),
        Err(ScreenError::Audit(_))
    ));
    assert!(!control.state().enabled);
    assert!(control.add(Path::new(APP), &audit).is_err());
    assert!(control.programs().is_empty());

    let control = dir.enabled("", &[APP]);
    assert!(control.remove(Path::new(APP), &audit).is_err());
    assert!(control.programs().is_empty());
    assert!(control.set_enabled(false, &audit).is_err());
    assert!(!control.state().enabled);
}
