//! The real helper against a real window, opened by this test through
//! PowerShell. Only that window is looked at. Runs when asked:
//! `cargo test -p evren-screen --test windows -- --ignored --nocapture`

#[cfg(not(windows))]
fn main() {
    let _ = evren_screen::helper_main(std::env::args_os().skip(1));
}

#[cfg(windows)]
fn main() {
    use std::{
        env,
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    use std::sync::atomic::AtomicBool;

    use evren_screen::{
        ActError, ActRequest, Action, ChildReader, Done, ReadRequest, Reader, Role, act::describe,
        record_digest, system_desktop,
    };

    if let Some(code) = evren_screen::helper_main(env::args_os().skip(1)) {
        std::process::exit(code);
    }
    if !env::args().any(|argument| argument == "--ignored") {
        println!("windows: skipped, needs --ignored");
        return;
    }

    const TITLE: &str = "Evren ekran sinamasi";
    let script = format!(
        r"
Add-Type -AssemblyName System.Windows.Forms
$form = New-Object Windows.Forms.Form
$form.Text = '{TITLE}'
$form.Width = 600
$form.Height = 500
$y = 10
function add($control) {{
    $control.Left = 10; $control.Top = $script:y; $control.Width = 500; $script:y += 40
    $form.Controls.Add($control)
}}
$password = New-Object Windows.Forms.TextBox
$password.UseSystemPasswordChar = $true
$password.Text = 'CokGizli987'
add $password
foreach ($i in 1..2) {{ $button = New-Object Windows.Forms.Button; $button.Text = 'Kaydet'; add $button }}
$long = New-Object Windows.Forms.TextBox
$long.Multiline = $true
$long.Height = 100
$long.Text = ('uzun satir ' * 800)
add $long
$y += 80
$check = New-Object Windows.Forms.CheckBox
$check.Text = 'Onaylandi'
$check.Checked = $true
add $check
$note = New-Object Windows.Forms.TextBox
$note.AccessibleName = 'Aciklama'
add $note
$result = New-Object Windows.Forms.TextBox
$result.AccessibleName = 'Sonuc'
add $result
$press = New-Object Windows.Forms.Button
$press.Text = 'Tikla'
$press.add_Click({{ $result.Text = 'basildi' }})
add $press
$radio = New-Object Windows.Forms.RadioButton
$radio.Text = 'Secenek'
add $radio
$form.WindowState = 'Minimized'
$timer = New-Object Windows.Forms.Timer
$timer.Interval = 180000
$timer.add_Tick({{ $form.Close() }})
$timer.Start()
[Windows.Forms.Application]::Run($form)
"
    );

    struct Shown(Child);
    impl Drop for Shown {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let shown = Shown(
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden"])
            .args(["-Command", &script])
            .stdout(Stdio::null())
            .spawn()
            .expect("PowerShell starts"),
    );
    let desktop = system_desktop();
    let deadline = Instant::now() + Duration::from_secs(30);
    let window = loop {
        // Only the window of the process started above.
        let found = desktop
            .windows()
            .into_iter()
            .find(|window| window.process == shown.0.id() && window.title == TITLE);
        if let Some(window) = found {
            break window;
        }
        assert!(Instant::now() < deadline, "the test window did not appear");
        thread::sleep(Duration::from_millis(200));
    };
    // The helper refuses elevated windows, so this cannot run as administrator,
    // which is why CI does not run it.
    assert!(
        window.elevation == evren_policy::screen::Elevation::Normal,
        "run this test without administrator rights"
    );
    thread::sleep(Duration::from_secs(1));

    let reader = ChildReader::system();
    let request = ReadRequest {
        window: window.id,
        process: window.process,
        program: window.program.to_string_lossy().into_owned(),
    };
    let started = Instant::now();
    let snapshot = reader.read(&request).expect("the window is read");
    let took = started.elapsed();

    for element in &snapshot.elements {
        println!(
            "{}{:?} {:?} value={:?} password={} {:?}",
            "  ".repeat(element.depth.into()),
            element.role,
            element.name,
            element
                .value
                .as_ref()
                .map(|v| v.chars().take(40).collect::<String>()),
            element.password,
            element.states,
        );
    }
    let of = |role| snapshot.elements.iter().filter(move |e| e.role == role);
    assert_eq!(snapshot.elements.iter().filter(|e| e.password).count(), 1);
    assert!(snapshot.elements.iter().all(|e| {
        !e.name.contains("CokGizli") && e.value.as_deref().is_none_or(|v| !v.contains("CokGizli"))
    }));
    assert_eq!(of(Role::Button).filter(|e| e.name == "Kaydet").count(), 2);
    let long = of(Role::Edit)
        .chain(of(Role::Document))
        .filter_map(|e| e.value.as_ref())
        .map(|v| v.chars().count())
        .max()
        .unwrap_or(0);
    assert!(long > 1000, "long text was read: {long}");
    assert!(of(Role::CheckBox).any(|e| e.states.checked == Some(true)));
    // The request for one thing to one element, on a reading made now.
    let asked = |role: Role, name: &str, action: Action| -> Result<ActRequest, ActError> {
        let seen = reader.read(&request).expect("the window is read");
        let target = describe(&seen, role, |other| other == name)?;
        Ok(ActRequest {
            window: window.id,
            process: window.process,
            program: window.program.to_string_lossy().into_owned(),
            title: window.title.clone(),
            record: record_digest(&seen, &window.title, &target),
            target,
            action,
        })
    };
    // A moved mouse stops an action, so it is tried again while someone is at
    // the computer.
    let send = |act_request: &ActRequest| {
        for _ in 0..20 {
            let started = Instant::now();
            match reader.act(act_request, &AtomicBool::new(false), &|| true) {
                Err(ActError::Stopped) => thread::sleep(Duration::from_secs(1)),
                other => {
                    println!(
                        "{}: {other:?} in {} ms",
                        act_request.target.name,
                        started.elapsed().as_millis()
                    );
                    return other;
                }
            }
        }
        Err(ActError::Stopped)
    };
    let act = |role: Role, name: &str, action: Action| -> Result<Done, ActError> {
        send(&asked(role, name, action)?)
    };
    let write = Action::Write("ilk satır ğüş".to_owned());
    assert_eq!(act(Role::Edit, "Aciklama", write), Ok(Done::Confirmed));
    assert_eq!(act(Role::Button, "Tikla", Action::Press), Ok(Done::Sent));
    assert_eq!(
        act(Role::CheckBox, "Onaylandi", Action::Tick),
        Ok(Done::Already)
    );
    assert_eq!(
        act(Role::CheckBox, "Onaylandi", Action::Untick),
        Ok(Done::Confirmed)
    );
    assert_eq!(
        act(Role::RadioButton, "Secenek", Action::Choose),
        Ok(Done::Confirmed)
    );
    assert_eq!(
        act(Role::Button, "Kaydet", Action::Press),
        Err(ActError::Ambiguous)
    );
    let after = reader.read(&request).expect("the window is read");
    let value = |name: &str| {
        after
            .elements
            .iter()
            .find(|e| e.name == name)
            .and_then(|e| e.value.clone())
    };
    assert_eq!(value("Aciklama").as_deref(), Some("ilk satır ğüş"));
    assert_eq!(value("Sonuc").as_deref(), Some("basildi"));
    assert!(
        after
            .elements
            .iter()
            .any(|e| { e.role == Role::CheckBox && e.states.checked == Some(false) })
    );
    assert!(
        after
            .elements
            .iter()
            .any(|e| e.name == "Secenek" && e.states.selected)
    );

    // A field changes between the reading and the press: nothing is done.
    let stale = asked(Role::CheckBox, "Onaylandi", Action::Tick).expect("the box is there");
    let other = Action::Write("başka kayıt".to_owned());
    assert_eq!(act(Role::Edit, "Aciklama", other), Ok(Done::Confirmed));
    assert_eq!(send(&stale), Err(ActError::Changed));
    let last = reader.read(&request).expect("the window is read");
    assert!(
        last.elements
            .iter()
            .any(|e| e.role == Role::CheckBox && e.states.checked == Some(false))
    );

    println!(
        "windows: ok. {} elements, {long} characters of the long text, {} ms with the child, cut={}",
        snapshot.elements.len(),
        took.as_millis(),
        snapshot.cut
    );
}
