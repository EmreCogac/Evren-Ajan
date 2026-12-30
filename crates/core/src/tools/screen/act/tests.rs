use std::{
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::AtomicBool,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use evren_policy::{
    approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision},
    config::PolicyConfig,
    screen::{Elevation, ScreenControl},
};
use evren_screen::{
    ActRequest, Desktop, Element, ReadError, ReadRequest, Reader, Snapshot, States, Window,
    record_digest,
};

use super::{super::ScreenRead, *};
use crate::{
    agent::{Agent, AgentEvent, ChatModel, Delta, ModelError, ModelTurn, testing::*},
    masked::MaskedModel,
    message::Message,
    registry::ToolRegistry,
    tools::testing::Sandbox,
};

pub(super) const PROGRAM: &str = r"C:\Program Files\Kurum\evrak.exe";
/// A made-up number that passes the check digits.
pub(super) const NUMBER: &str = "10000000146";

#[derive(Clone, Default)]
pub(super) struct Fake(Arc<Mutex<State>>);

#[derive(Default)]
pub(super) struct State {
    pub(super) windows: Vec<Window>,
    pub(super) elements: Vec<Element>,
    /// What the window holds by the time the child looks again.
    pub(super) later: Option<Vec<Element>>,
    pub(super) acted: Vec<(Described, Action)>,
    /// How the child ends instead of doing the action.
    pub(super) fails: Option<ActError>,
    /// The title the window takes while the question about an action is open.
    pub(super) renames_to: Option<String>,
}

impl Fake {
    pub(super) fn state(&self) -> std::sync::MutexGuard<'_, State> {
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
        Ok(Snapshot {
            elements: self.state().elements.clone(),
            ..Snapshot::default()
        })
    }

    /// Stands in for the child: the same rules on what the window holds now.
    fn act(
        &self,
        request: &ActRequest,
        _cancel: &AtomicBool,
        confirm: &dyn Fn() -> bool,
    ) -> Result<Done, ActError> {
        let now = {
            let state = self.state();
            Snapshot {
                elements: state.later.clone().unwrap_or(state.elements.clone()),
                ..Snapshot::default()
            }
        };
        let found = describe(&now, request.target.role, |name| {
            name == request.target.name
        })?;
        if found != request.target {
            return Err(ActError::Missing);
        }
        if record_digest(&now, &request.title, &request.target) != request.record {
            return Err(ActError::Changed);
        }
        if !confirm() {
            return Err(ActError::Changed);
        }
        let mut state = self.state();
        if let Some(error) = state.fails {
            return Err(error);
        }
        state.acted.push((found, request.action.clone()));
        // Only what a press does cannot be seen on the element.
        Ok(match request.action {
            Action::Press => Done::Sent,
            _ => Done::Confirmed,
        })
    }
}

struct Answers {
    /// For actions; reading is always approved.
    decision: UserDecision,
    seen: Arc<Mutex<Vec<String>>>,
    fake: Fake,
}

impl Approver for Answers {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        if request.tool != NAME {
            return Ok(Some(UserDecision::Approved));
        }
        assert_eq!(request.level, ApprovalLevel::Command);
        self.seen.lock().unwrap().push(format!(
            "{}\n{}",
            request.target,
            request.details.unwrap_or_default()
        ));
        let mut state = self.fake.state();
        if let Some(title) = state.renames_to.take() {
            state.windows[0].title = title;
        }
        Ok(Some(self.decision))
    }
}

pub(super) fn element(role: Role, name: &str) -> Element {
    Element {
        depth: 1,
        role,
        name: name.to_owned(),
        value: None,
        password: false,
        states: States::default(),
    }
}

pub(super) fn call(action: &str, role: &str, name: &str) -> Value {
    json!({"window": 7, "action": action, "role": role, "name": name})
}

pub(super) fn write(role: &str, name: &str, text: &str) -> Value {
    json!({"window": 7, "action": "write", "role": role, "name": name, "text": text})
}

/// A model that writes `[[TCKN_1]]` as the placeholder it was really sent,
/// which carries a part that differs from one conversation to the next.
struct Copying(FakeModel);

impl ChatModel for Copying {
    async fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Result<ModelTurn, ModelError> {
        let mut turn = self.0.complete(messages, tools_json, on_delta).await?;
        let placeholder = messages.iter().find_map(|message| match message {
            Message::User { content } => content
                .split_whitespace()
                .find(|word| word.starts_with("[[TCKN_")),
            _ => None,
        });
        if let Some(placeholder) = placeholder {
            for call in &mut turn.tool_calls {
                let text = call.arguments.to_string();
                call.arguments =
                    serde_json::from_str(&text.replace("[[TCKN_1]]", placeholder)).unwrap();
            }
        }
        Ok(turn)
    }
}

pub(super) struct Run {
    /// The results of the `screen_act` calls.
    pub(super) results: Vec<String>,
    pub(super) asked: Vec<String>,
    /// Every tool result as the model got it last.
    pub(super) sent: String,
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

pub(super) struct Setup {
    pub(super) sandbox: Sandbox,
    pub(super) fake: Fake,
    pub(super) control: ScreenControl,
    _limit: mpsc::Sender<()>,
}

impl Setup {
    pub(super) fn new(elements: Vec<Element>) -> Self {
        let sandbox = Sandbox::new();
        let data = sandbox.path("data");
        fs::create_dir_all(&data).unwrap();
        let control = ScreenControl::new(PolicyConfig::for_tests(None, false), data)
            .with_folder_listing(|_| Some(Vec::new()));
        let audit = &sandbox.context.audit;
        control.set_enabled(true, audit).unwrap();
        control.add(Path::new(PROGRAM), audit).unwrap();
        let fake = Fake::default();
        fake.state().elements = elements;
        fake.state().windows = vec![Window {
            id: 7,
            process: 42,
            program: PROGRAM.into(),
            elevation: Elevation::Normal,
            title: "Evrak kaydı".to_owned(),
        }];
        Self {
            sandbox,
            fake,
            control,
            _limit: time_limit(),
        }
    }

    pub(super) fn tools(&self) -> (ScreenRead, ScreenAct) {
        let screen = Screen::new(
            self.control.clone(),
            Box::new(self.fake.clone()),
            Box::new(self.fake.clone()),
        );
        let read = ScreenRead::new(screen, Arc::clone(&self.sandbox.context.audit)).unwrap();
        let act = read.act_tool();
        (read, act)
    }

    /// Reads the window, then runs the calls, with masking on.
    pub(super) async fn run(&self, decision: UserDecision, acts: &[Value]) -> Run {
        self.turns(decision, acts, false).await
    }

    /// With `reread`, the window is read again before every call after the
    /// first; the results are then those of the calls alone.
    async fn turns(&self, decision: UserDecision, acts: &[Value], reread: bool) -> Run {
        let read_turn = || calls(super::super::NAME, json!({"window": 7}));
        let mut turns = Vec::new();
        for (index, act) in acts.iter().enumerate() {
            if index == 0 || reread {
                turns.push(read_turn());
            }
            turns.push(calls(NAME, act.clone()));
        }
        turns.push(says("Tamam."));
        let (read, act) = self.tools();
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(read)).unwrap();
        registry.register(Box::new(act)).unwrap();
        let seen = Arc::default();
        let approver = Answers {
            decision,
            seen: Arc::clone(&seen),
            fake: self.fake.clone(),
        };
        let model = MaskedModel::new(Copying(FakeModel::new(turns)), true);
        let mut agent = Agent::new(model, approver, registry);
        tokio::time::timeout(
            Duration::from_secs(30),
            agent.run(
                &format!("{NUMBER} numaralı kaydı işle"),
                &mut |_: AgentEvent<'_>| {},
            ),
        )
        .await
        .unwrap()
        .unwrap();
        let results = agent
            .history()
            .iter()
            .filter_map(|message| match message {
                Message::Tool { content, .. } => Some(content.clone()),
                _ => None,
            })
            .skip(1)
            .step_by(if reread { 2 } else { 1 })
            .collect();
        let sent = agent.model().inner().0.seen.lock().unwrap();
        let sent = sent
            .last()
            .unwrap()
            .0
            .iter()
            .filter_map(|message| match message {
                Message::Tool { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let asked = seen.lock().unwrap().clone();
        Run {
            results,
            asked,
            sent,
        }
    }
}

fn form() -> Vec<Element> {
    let mut password = element(Role::Edit, "Şifre");
    password.password = true;
    vec![
        element(Role::Button, "Kaydet"),
        element(Role::Button, "Gönder"),
        element(Role::Edit, "Açıklama"),
        element(Role::CheckBox, "Acil"),
        password,
    ]
}

#[tokio::test]
async fn every_action_is_asked_about_and_the_question_says_everything() {
    let setup = Setup::new(form());
    let press = call("press", "düğme", "Kaydet");
    let run = setup
        .turns(
            UserDecision::Approved,
            &[
                press.clone(),
                press,
                call("press", "düğme", "Gönder"),
                write("metin kutusu", "Açıklama", "birinci satır\nDİKKAT yok"),
            ],
            true,
        )
        .await;

    assert_eq!(run.asked.len(), 4);
    for asked in &run.asked {
        for part in ["GERİ ALINAMAZ", "öne gelebilir", "evrak.exe", "Evrak kaydı"] {
            assert!(asked.contains(part), "{part}: {asked}");
        }
    }
    assert!(run.asked[0].contains("BASILACAK") && run.asked[0].contains("\"Kaydet\""));
    assert!(!run.asked[0].contains("çağrıştırıyor"));
    assert!(run.asked[2].contains("çağrıştırıyor"));
    assert!(run.asked[3].contains("\n| birinci satır\n| DİKKAT yok"));
    assert!(run.results[..3].iter().all(|r| r.contains("kabul etti")));
    assert!(
        run.results[3].contains("sonuç görüldü"),
        "{}",
        run.results[3]
    );
    let acted: Vec<_> = setup
        .fake
        .state()
        .acted
        .iter()
        .map(|a| a.1.clone())
        .collect();
    assert_eq!(
        acted,
        [
            Action::Press,
            Action::Press,
            Action::Press,
            Action::Write("birinci satır\nDİKKAT yok".to_owned()),
        ]
    );

    let audit = setup.sandbox.audit_text();
    assert!(audit.contains("evrak.exe: basma") && audit.contains("evrak.exe: yazma"));
    for content in [
        "Evrak kaydı",
        "Kaydet",
        "Gönder",
        "Açıklama",
        "birinci",
        "Kurum",
    ] {
        assert!(!audit.contains(content), "{content}");
    }
}

#[tokio::test]
async fn a_refusal_or_a_change_after_the_question_does_nothing() {
    let press = call("press", "düğme", "Kaydet");
    let setup = Setup::new(form());
    let run = setup
        .run(UserDecision::Denied, std::slice::from_ref(&press))
        .await;
    assert!(run.results[0].starts_with("Hata:"));
    assert!(setup.fake.state().acted.is_empty());

    let setup = Setup::new(form());
    setup.fake.state().renames_to = Some("Başka kayıt".to_owned());
    let run = setup
        .run(UserDecision::Approved, std::slice::from_ref(&press))
        .await;
    assert!(run.results[0].contains("değişti"), "{}", run.results[0]);
    assert!(setup.fake.state().acted.is_empty());

    for later in [
        vec![element(Role::Button, "Sil")],
        vec![
            element(Role::Button, "Kaydet"),
            element(Role::Button, "Kaydet"),
        ],
        vec![
            element(Role::Text, "uyarı"),
            element(Role::Button, "Kaydet"),
        ],
    ] {
        let setup = Setup::new(form());
        setup.fake.state().later = Some(later);
        let run = setup
            .run(UserDecision::Approved, std::slice::from_ref(&press))
            .await;
        assert!(run.results[0].starts_with("Hata:"), "{}", run.results[0]);
        assert!(setup.fake.state().acted.is_empty());
    }
}

/// A form on one record, with a clock as plain text.
fn record(name: &str, note: &str, clock: &str) -> Vec<Element> {
    let mut holder = element(Role::Edit, "Ad");
    holder.value = Some(name.to_owned());
    let mut field = element(Role::Edit, "Açıklama");
    field.value = Some(note.to_owned());
    vec![
        holder,
        field,
        element(Role::Text, clock),
        element(Role::Button, "Kaydet"),
    ]
}

#[tokio::test]
async fn a_window_that_shows_another_record_by_then_is_left_alone() {
    let before = || record("Deneme Bir", "eski", "10:00:01");
    let press = call("press", "düğme", "Kaydet");
    let over = write("metin kutusu", "Açıklama", "yeni");
    for (later, action) in [
        (record("Deneme İki", "eski", "10:00:01"), &press),
        (record("Deneme Bir", "başka", "10:00:01"), &over),
    ] {
        let setup = Setup::new(before());
        setup.fake.state().later = Some(later);
        let run = setup
            .run(UserDecision::Approved, &[action.clone(), action.clone()])
            .await;
        assert!(run.results[0].contains("farklı"), "{}", run.results[0]);
        // That reading is out of date: nothing more is asked on it.
        assert!(
            run.results[1].contains("Önce screen_read"),
            "{}",
            run.results[1]
        );
        assert_eq!(run.asked.len(), 1);
        assert!(setup.fake.state().acted.is_empty());
    }

    let setup = Setup::new(before());
    setup.fake.state().later = Some(record("Deneme Bir", "eski", "10:00:59"));
    let run = setup
        .run(UserDecision::Approved, &[press.clone(), press])
        .await;
    assert!(run.results[0].contains("kabul etti"), "{}", run.results[0]);
    // What the window holds after an action has to be read before the next.
    assert!(
        run.results[1].contains("Önce screen_read"),
        "{}",
        run.results[1]
    );
    assert_eq!(setup.fake.state().acted.len(), 1);
}

#[tokio::test]
async fn what_cannot_be_done_is_not_even_asked_about() {
    let mut elements = form();
    elements.push(element(Role::Button, "İki"));
    elements.push(element(Role::Button, "İki"));
    let mut disabled = element(Role::Button, "Onayla");
    disabled.states.disabled = true;
    elements.push(disabled);
    let setup = Setup::new(elements);
    let long = "a".repeat(MAX_WRITTEN_CHARS + 1);
    let run = setup
        .run(
            UserDecision::Approved,
            &[
                write("metin kutusu", "Şifre", "x"),
                call("press", "düğme", "İki"),
                call("press", "düğme", "Onayla"),
                call("press", "düğme", "Yok"),
                call("press", "metin kutusu", "Açıklama"),
                write("metin kutusu", "Açıklama", "gizli\u{202e}ters"),
                write("metin kutusu", "Açıklama", &long),
                call("type", "düğme", "Kaydet"),
                json!({"window": 8, "action": "press", "role": "düğme", "name": "Kaydet"}),
            ],
        )
        .await;
    assert_eq!(run.results.len(), 9);
    assert!(
        run.results.iter().all(|r| r.starts_with("Hata:")),
        "{:?}",
        run.results
    );
    assert!(run.asked.is_empty());
    assert!(setup.fake.state().acted.is_empty());
}

#[tokio::test]
async fn an_unclear_end_is_said_once_and_needs_a_new_reading() {
    let setup = Setup::new(form());
    setup.fake.state().fails = Some(ActError::Unclear);
    let press = call("press", "düğme", "Kaydet");
    let run = setup
        .run(UserDecision::Approved, &[press.clone(), press])
        .await;
    assert!(run.results[0].contains("yapılmış da olabilir"));
    assert!(
        run.results[1].contains("Önce screen_read"),
        "{}",
        run.results[1]
    );
    assert_eq!(run.asked.len(), 1);
    assert!(setup.sandbox.audit_text().contains("failed"));
}

#[tokio::test]
async fn a_result_that_does_not_show_is_not_reported_as_done() {
    let setup = Setup::new(form());
    setup.fake.state().fails = Some(ActError::NotShown);
    let over = write("metin kutusu", "Açıklama", "yeni");
    let run = setup
        .run(UserDecision::Approved, &[over.clone(), over])
        .await;
    assert!(run.results[0].starts_with("Hata:"), "{}", run.results[0]);
    assert!(run.results[0].contains("görünmüyor"), "{}", run.results[0]);
    assert!(
        run.results[1].contains("Önce screen_read"),
        "{}",
        run.results[1]
    );
    assert_eq!(run.asked.len(), 1);
}

#[tokio::test]
async fn a_hidden_value_is_written_as_it_is_and_shown_to_the_user() {
    let setup = Setup::new(form());
    let run = setup
        .run(
            UserDecision::Approved,
            &[write("metin kutusu", "Açıklama", "No: [[TCKN_1]]")],
        )
        .await;
    let written = format!("No: {NUMBER}");
    assert!(run.asked[0].contains(&written), "{}", run.asked[0]);
    let acted = setup.fake.state().acted.first().map(|a| a.1.clone());
    assert_eq!(acted, Some(Action::Write(written)), "{:?}", run.results);
    assert!(!run.sent.contains(NUMBER));
}

#[tokio::test]
async fn without_approval_or_with_other_arguments_nothing_happens() {
    let setup = Setup::new(form());
    let (read, act) = setup.tools();
    let read_call = json!({"window": 7});
    read.approval_details(&read_call).unwrap();
    read.execute(&read_call).await.unwrap();

    let press = call("press", "düğme", "Kaydet");
    assert!(act.execute(&press).await.is_err());
    act.approval_details(&press).unwrap();
    let other = call("press", "düğme", "Gönder");
    assert!(act.execute(&other).await.is_err());
    // The question was spent by the call above.
    assert!(act.execute(&press).await.is_err());
    assert!(setup.fake.state().acted.is_empty());
}

#[test]
fn risky_names_are_seen_in_every_spelling() {
    for name in [
        "Gönder",
        "GÖNDER",
        "Gonder",
        "Go\u{308}nder",
        "Gön\u{200b}der",
        "G&önder",
        "Kaydı Sil",
        "Ödeme yap",
        "E-İmzala",
        "Onaylıyorum",
        "İptal et",
        "KAPAT",
        "Submit",
    ] {
        assert!(sounds_risky(name), "{name:?}");
    }
    for name in ["Kaydet", "Yazdır", "Asil üye", "Ara", "Listele", ""] {
        assert!(!sounds_risky(name), "{name:?}");
    }
}
