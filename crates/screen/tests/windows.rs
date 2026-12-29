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

    use evren_screen::{ChildReader, ReadRequest, Reader, Role, system_desktop};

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
$timer = New-Object Windows.Forms.Timer
$timer.Interval = 60000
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
    println!(
        "windows: ok. {} elements, {long} characters of the long text, {} ms with the child, cut={}",
        snapshot.elements.len(),
        took.as_millis(),
        snapshot.cut
    );
}
