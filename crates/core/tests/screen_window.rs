//! Phase 7 from end to end: a scripted model reads a sample window that has no
//! file behind it, fills a field and presses a button, each after a yes at the
//! real approval gate, with the real helper child. A first round with a no
//! changes nothing. Runs when asked, without administrator rights:
//! `cargo test -p evren-core --test screen_window -- --ignored --nocapture`
//!
//! The window belongs to PowerShell, which the program never lets the helper
//! touch. So the test tells the policy that the window's program is an ordinary
//! one below Program Files, and tells the child the real path again. Window,
//! process, title, reading and acting are real.

#[cfg(not(windows))]
fn main() {
    let _ = evren_core::helper_main(std::env::args_os().skip(1));
}

#[cfg(windows)]
fn main() {
    if let Some(code) = evren_core::helper_main(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    if !std::env::args().any(|argument| argument == "--ignored") {
        println!("screen_window: skipped, needs --ignored");
        return;
    }
    windows::run();
}

#[cfg(windows)]
mod windows {
    use std::{
        path::PathBuf,
        process::{Child, Command, Stdio},
        sync::{Arc, Mutex, atomic::AtomicBool},
        thread,
        time::{Duration, Instant},
    };

    use evren_client::{auth::ApiKey, client::EvrenClient};
    use evren_core::{
        agent::{Agent, AgentEvent},
        evren::EvrenModel,
        masked::MaskedModel,
        registry::ToolRegistry,
        tools::screen::ScreenRead,
    };
    use evren_policy::{
        approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision},
        audit::AuditLog,
        config::PolicyConfig,
        screen::{Elevation, ScreenControl},
    };
    use evren_screen::{
        ActError, ActRequest, ChildReader, Desktop, Done, ReadError, ReadRequest, Reader, Screen,
        Snapshot, Window, system_desktop,
    };
    use serde_json::{Value, json};
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{method, path},
    };

    const TITLE: &str = "Evren ajan sinamasi";
    /// Where the policy is told the window's program is installed.
    const PRETENDED: &str = r"C:\Program Files\Evren Sinama\ornek.exe";
    /// Made up; only the check digits are right.
    const IDENTITY: &str = "12345678950";
    const TYPED: &str = "Deneme Çağlar";

    struct Shown(Child);
    impl Drop for Shown {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn show() -> Shown {
        let script = format!(
            r"
Add-Type -AssemblyName System.Windows.Forms
$form = New-Object Windows.Forms.Form
$form.Text = '{TITLE}'
$form.Width = 500
$form.Height = 300
$y = 10
function add($control) {{
    $control.Left = 10; $control.Top = $script:y; $control.Width = 400; $script:y += 40
    $form.Controls.Add($control)
}}
$label = New-Object Windows.Forms.Label
$label.Text = 'TC kimlik: {IDENTITY}'
add $label
$name = New-Object Windows.Forms.TextBox
$name.AccessibleName = 'Ad Soyad'
add $name
$result = New-Object Windows.Forms.TextBox
$result.AccessibleName = 'Sonuc'
add $result
$press = New-Object Windows.Forms.Button
$press.Text = 'Kaydet'
$press.add_Click({{ $result.Text = 'kaydedildi: ' + $name.Text }})
add $press
$form.WindowState = 'Minimized'
$timer = New-Object Windows.Forms.Timer
$timer.Interval = 180000
$timer.add_Tick({{ $form.Close() }})
$timer.Start()
[Windows.Forms.Application]::Run($form)
"
        );
        Shown(
            Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden"])
                .args(["-Command", &script])
                .stdout(Stdio::null())
                .spawn()
                .expect("PowerShell starts"),
        )
    }

    /// Only the sample window, shown as the pretended program. Nothing else on
    /// this computer is offered to the model.
    struct OnlyIt(Window);

    impl OnlyIt {
        fn now(&self) -> Option<Window> {
            let mut window = system_desktop().window(self.0.id)?;
            if window.process != self.0.process || window.program != self.0.program {
                return None;
            }
            window.program = PathBuf::from(PRETENDED);
            Some(window)
        }
    }

    impl Desktop for OnlyIt {
        fn windows(&self) -> Vec<Window> {
            self.now().into_iter().collect()
        }

        fn window(&self, id: i64) -> Option<Window> {
            self.now().filter(|window| window.id == id)
        }
    }

    /// The real helper child, told where the program really is.
    struct RealPath(ChildReader, String);

    impl Reader for RealPath {
        fn read(&self, request: &ReadRequest) -> Result<Snapshot, ReadError> {
            self.0.read(&ReadRequest {
                window: request.window,
                process: request.process,
                program: self.1.clone(),
            })
        }

        fn act(
            &self,
            request: &ActRequest,
            cancel: &AtomicBool,
            confirm: &dyn Fn() -> bool,
        ) -> Result<Done, ActError> {
            let request = ActRequest {
                window: request.window,
                process: request.process,
                program: self.1.clone(),
                title: request.title.clone(),
                target: request.target.clone(),
                action: request.action.clone(),
                record: request.record,
            };
            self.0.act(&request, cancel, confirm)
        }
    }

    /// Answers reading questions with yes, and actions with `acts`.
    struct Person {
        acts: UserDecision,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Approver for Person {
        async fn request_approval(
            &self,
            request: ApprovalRequest<'_>,
        ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
            println!("asked: {} {}", request.tool, request.target);
            self.asked.lock().unwrap().push(request.tool.to_owned());
            Ok(Some(if request.tool == "screen_act" {
                self.acts
            } else {
                UserDecision::Approved
            }))
        }
    }

    fn answer(delta: Value, finish: &str) -> ResponseTemplate {
        let chunk = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
        let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
        ResponseTemplate::new(200).set_body_raw(
            format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
            "text/event-stream",
        )
    }

    fn calls(number: usize, tool: &str, arguments: Value) -> ResponseTemplate {
        let call = json!({"index": 0, "id": format!("call-{number}"), "type": "function",
            "function": {"name": tool, "arguments": arguments.to_string()}});
        answer(json!({ "tool_calls": [call] }), "tool_calls")
    }

    /// List, read, fill, read, press, read again: after an action the tool wants
    /// a fresh reading before the next one. An action the helper did not do
    /// because the mouse moved is asked for again.
    fn model(request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let results: Vec<&str> = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "tool")
            .filter_map(|message| message["content"].as_str())
            .collect();
        let stopped = ActError::Stopped.message();
        let done = results.iter().filter(|r| !r.contains(stopped)).count();
        let number = results.len();
        let window: i64 = results
            .first()
            .and_then(|list| list.split("window=").nth(1))
            .and_then(|rest| rest.split(' ').next())
            .and_then(|id| id.parse().ok())
            .unwrap_or_default();
        let act = |action: &str, role: &str, name: &str| {
            let mut arguments =
                json!({"window": window, "action": action, "role": role, "name": name});
            if action == "write" {
                arguments["text"] = json!(TYPED);
            }
            calls(number, "screen_act", arguments)
        };
        match done {
            _ if number > 20 => answer(json!({"content": "Olmadı."}), "stop"),
            0 => calls(number, "screen_read", json!({})),
            1 => calls(number, "screen_read", json!({"window": window})),
            2 => act("write", "metin kutusu", "Ad Soyad"),
            3 => calls(number, "screen_read", json!({"window": window})),
            4 => act("press", "düğme", "Kaydet"),
            5 => calls(number, "screen_read", json!({"window": window})),
            _ => answer(json!({"content": "Bitti."}), "stop"),
        }
    }

    /// Runs the whole job once and returns what was sent to the mock.
    fn job(window: &Window, person: Person, data: &std::path::Path) -> Vec<String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/chat/completions"))
                .respond_with(model)
                .mount(&server)
                .await;
            let client = EvrenClient::for_loopback(
                &format!("{}/v1", server.uri()),
                ApiKey::new("evren_llm_test").unwrap(),
            )
            .unwrap();

            let audit = Arc::new(AuditLog::open(&data.join("audit.jsonl")).unwrap());
            let control = ScreenControl::new(PolicyConfig::for_tests(None, false), data.to_owned())
                .with_folder_listing(|_| Some(Vec::new()));
            control.set_enabled(true, &audit).unwrap();
            control.add(PRETENDED.as_ref(), &audit).unwrap();
            let real = window.program.to_string_lossy().into_owned();
            let screen = Screen::new(
                control,
                Box::new(OnlyIt(window.clone())),
                Box::new(RealPath(ChildReader::system(), real)),
            );
            let read = ScreenRead::new(screen, audit).expect("the helper is on");
            let mut registry = ToolRegistry::new();
            let act = read.act_tool();
            registry.register(Box::new(read)).unwrap();
            registry.register(Box::new(act)).unwrap();

            let model = MaskedModel::new(EvrenModel::new(client, "m"), true);
            Agent::new(model, person, registry)
                .run(
                    "Sınama penceresine adımı yaz ve Kaydet'e bas.",
                    &mut |event: AgentEvent<'_>| {
                        if let AgentEvent::ToolFinished { name, result } = event {
                            println!("{name}: {result:?}");
                        }
                    },
                )
                .await
                .unwrap();

            server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .map(|request| String::from_utf8_lossy(&request.body).into_owned())
                .collect()
        })
    }

    /// What the two boxes of the window hold, read with the real helper.
    fn boxes(window: &Window) -> (String, String) {
        let snapshot = ChildReader::system()
            .read(&ReadRequest {
                window: window.id,
                process: window.process,
                program: window.program.to_string_lossy().into_owned(),
            })
            .expect("the window is read");
        let value = |name: &str| {
            snapshot
                .elements
                .iter()
                .find(|element| element.name == name)
                .and_then(|element| element.value.clone())
                .unwrap_or_default()
        };
        (value("Ad Soyad"), value("Sonuc"))
    }

    fn nothing_but_text(sent: &[String]) {
        for body in sent {
            for image in ["image_url", "data:image", "input_image", "iVBORw0KGgo"] {
                assert!(!body.contains(image), "{image} was sent");
            }
            assert!(!body.contains(IDENTITY), "the identity number was sent");
        }
    }

    pub fn run() {
        let shown = show();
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
        assert!(
            window.elevation == Elevation::Normal,
            "run this test without administrator rights"
        );
        thread::sleep(Duration::from_secs(1));

        let data = std::env::temp_dir().join(format!("evren-screen-job-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();

        let asked = Arc::default();
        let person = Person {
            acts: UserDecision::Denied,
            asked: Arc::clone(&asked),
        };
        let sent = job(&window, person, &data);
        nothing_but_text(&sent);
        assert_eq!(boxes(&window), (String::new(), String::new()));
        assert_eq!(
            asked
                .lock()
                .unwrap()
                .iter()
                .filter(|t| *t == "screen_act")
                .count(),
            2
        );

        let asked = Arc::default();
        let person = Person {
            acts: UserDecision::Approved,
            asked: Arc::clone(&asked),
        };
        let sent = job(&window, person, &data);
        nothing_but_text(&sent);
        assert!(sent.iter().any(|body| body.contains("TCKN_1")));
        assert_eq!(
            boxes(&window),
            (TYPED.to_owned(), format!("kaydedildi: {TYPED}"))
        );
        let asked = asked.lock().unwrap();
        let actions = asked.iter().filter(|tool| *tool == "screen_act").count();
        assert!(actions >= 2 && asked.len() >= 5, "{asked:?}");

        let _ = std::fs::remove_dir_all(&data);
        println!("screen_window: ok");
    }
}
