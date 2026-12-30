//! The chat commands end to end, against a scripted fake EVREN.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::time::Duration;

use evren_client::keystore::{HistoryKey, KeyStoreError};
use evren_core::history::KeyVault;
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use evren_policy::config::PolicyConfig;

use super::*;
use crate::bridge::tests::{App, Folder, app};

type Keys = Arc<Mutex<HashMap<String, [u8; 32]>>>;

struct MemoryVault(Keys);

impl KeyVault for MemoryVault {
    fn load(&self, id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        Ok(lock(&self.0).get(id).copied().map(HistoryKey::from_bytes))
    }

    fn save(&self, id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        lock(&self.0).insert(id.to_owned(), *key.expose_bytes());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), KeyStoreError> {
        lock(&self.0).remove(id);
        Ok(())
    }
}

/// The next answers of the gateway, in order. With none left it echoes the
/// question, placeholders and all.
type Script = Arc<Mutex<VecDeque<ResponseTemplate>>>;

fn stream(delta: Value, finish: &str) -> ResponseTemplate {
    let chunk = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
    let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
    ResponseTemplate::new(200)
        .insert_header("x-evren-daily-remaining-tokens", "4321")
        .set_body_raw(
            format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
            "text/event-stream",
        )
}

fn says(text: &str) -> ResponseTemplate {
    stream(json!({ "content": text }), "stop")
}

fn calls(tool: &str, arguments: Value) -> ResponseTemplate {
    let call = json!({"index": 0, "id": "call-1", "type": "function",
        "function": {"name": tool, "arguments": arguments.to_string()}});
    stream(json!({ "tool_calls": [call] }), "tool_calls")
}

fn writes(name: &str, content: &str) -> ResponseTemplate {
    calls("write_file", json!({"path": name, "content": content}))
}

fn fails(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .insert_header("retry-after", "1")
        .set_body_json(json!({"error": {"code": code, "message": "gizli sunucu metni"}}))
}

struct Chatting {
    app: App,
    server: MockServer,
    script: Script,
    folder: Folder,
    listed: Listed,
}

/// What the gateway lists, each with whether it can use tools; `None` makes the
/// list fail.
type Listed = Arc<Mutex<Option<Vec<(&'static str, bool)>>>>;

async fn chatting() -> Chatting {
    let server = MockServer::start().await;
    let script = Script::default();
    let listed: Listed = Arc::new(Mutex::new(Some(vec![("m", true)])));
    let models = Arc::clone(&listed);
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(move |_: &Request| match &*lock(&models) {
            Some(models) => {
                let data: Vec<_> = models
                    .iter()
                    .map(|(id, tools)| json!({"id": id, "capabilities": {"tools": tools}}))
                    .collect();
                ResponseTemplate::new(200).set_body_json(json!({ "data": data }))
            }
            None => fails(400, "unknown"),
        })
        .mount(&server)
        .await;
    let next = Arc::clone(&script);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |request: &Request| {
            lock(&next).pop_front().unwrap_or_else(|| {
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                let question = body["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|message| message["role"] == "user")
                    .and_then(|message| message["content"].as_str())
                    .unwrap_or_default();
                says(question)
            })
        })
        .mount(&server)
        .await;
    let mut app = app(&server);
    let keys = Keys::default();
    app.bridge.host.vault =
        Arc::new(move || Ok(Box::new(MemoryVault(Arc::clone(&keys))) as Box<dyn KeyVault>));
    let folder = Folder::new();
    fs::create_dir_all(&folder.0).unwrap();
    app.bridge.folder_set(folder.0.clone()).await.unwrap();
    Chatting {
        app,
        server,
        script,
        folder,
        listed,
    }
}

impl Chatting {
    fn bridge(&self) -> &Bridge {
        &self.app.bridge
    }

    fn plan(&self, answers: impl IntoIterator<Item = ResponseTemplate>) {
        lock(&self.script).extend(answers);
    }

    /// Sends and lets `act` react to each message while the run goes on.
    async fn send(
        &self,
        text: &str,
        mut act: impl AsyncFnMut(&Bridge, &Value),
    ) -> (Result<&'static str, CommandError>, Vec<Value>) {
        let (sender, mut receiver) = unbounded_channel();
        let sink: Sink =
            Arc::new(move |event| sender.send(serde_json::to_value(event).unwrap()).is_ok());
        let run = self
            .bridge()
            .chat_send(Zeroizing::new(text.to_owned()), sink);
        tokio::pin!(run);
        let mut events = Vec::new();
        let result = loop {
            tokio::select! {
                biased;
                Some(event) = receiver.recv() => {
                    act(self.bridge(), &event).await;
                    events.push(event);
                }
                result = &mut run => break result,
            }
        };
        while let Ok(event) = receiver.try_recv() {
            events.push(event);
        }
        (result.map(|end| end.ended), events)
    }

    async fn ask(&self, text: &str) -> (Result<&'static str, CommandError>, Vec<Value>) {
        self.send(text, async |_, _| {}).await
    }

    async fn answer(
        &self,
        text: &str,
        allow: bool,
    ) -> (Result<&'static str, CommandError>, Vec<Value>) {
        self.send(text, async |bridge, event| {
            if event["type"] == "approval" {
                bridge
                    .approval_answer(event["id"].as_u64().unwrap(), allow)
                    .unwrap();
            }
        })
        .await
    }

    /// The bodies of every request for an answer.
    async fn requests(&self) -> Vec<String> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/v1/chat/completions")
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .collect()
    }

    fn list(&self, models: &[(&'static str, bool)]) {
        *lock(&self.listed) = Some(models.to_vec());
    }

    /// The model each request for an answer named.
    async fn asked_models(&self) -> Vec<String> {
        self.requests()
            .await
            .iter()
            .map(|body| {
                let body: Value = serde_json::from_str(body).unwrap();
                body["model"].as_str().unwrap().to_owned()
            })
            .collect()
    }

    fn saved_model(&self) -> Option<String> {
        UserSettings::load(&self.app.folder.0)
            .model
            .map(|model| model.as_str().to_owned())
    }

    async fn pick(&self, id: &str) {
        self.bridge().model_set(Some(id.to_owned())).await.unwrap();
    }

    fn file(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.folder.0.join(name)).ok()
    }
}

fn states(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter(|event| event["type"] == "tool")
        .map(|event| event["state"].as_str().unwrap())
        .collect()
}

fn text_of(events: &[Value]) -> String {
    events
        .iter()
        .filter(|event| event["type"] == "text")
        .filter_map(|event| event["text"].as_str())
        .collect()
}

fn code<T>(result: Result<T, CommandError>) -> &'static str {
    result.err().expect("an error").code
}

/// A made-up identity number whose check digits are right.
fn identity_number() -> String {
    let mut digits = [1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0];
    let odd: u32 = digits[..9].iter().step_by(2).sum();
    let even: u32 = digits[1..8].iter().step_by(2).sum();
    digits[9] = (odd * 7 + 10 - even % 10) % 10;
    digits[10] = digits[..10].iter().sum::<u32>() % 10;
    digits.iter().map(ToString::to_string).collect()
}

#[tokio::test]
async fn a_change_is_asked_made_shown_and_undone() {
    let chat = chatting().await;
    assert!(chat.bridge().undo_peek().is_none());
    chat.plan([writes("a.txt", "merhaba"), says("Yazdım.")]);
    let mut asked = None;
    let (result, events) = chat
        .send("Yaz", async |bridge, event| {
            if event["type"] == "approval" {
                assert_eq!(event["level"], "write");
                assert_eq!(event["target"], "a.txt");
                assert!(event["details"].as_str().unwrap().contains("merhaba"));
                let id = event["id"].as_u64().unwrap();
                assert_eq!(code(bridge.approval_answer(id + 100, true)), "not_found");
                bridge.approval_answer(id, true).unwrap();
                assert_eq!(code(bridge.approval_answer(id, true)), "not_found");
                asked = Some(event["id"].clone());
            }
        })
        .await;
    assert_eq!(result.unwrap(), "done");
    assert_eq!(states(&events), ["started", "done"]);
    let step = events.iter().find(|event| event["type"] == "tool").unwrap();
    assert_eq!(Some(step["id"].clone()), asked);
    assert!(events.contains(&json!({"type": "quota", "remainingTokens": 4321})));
    assert_eq!(text_of(&events), "Yazdım.");
    assert_eq!(chat.file("a.txt").as_deref(), Some("merhaba"));

    assert_eq!(chat.bridge().undo_peek().unwrap().target, "a.txt");
    assert_eq!(chat.bridge().undo().await.unwrap().target, "a.txt");
    assert_eq!(chat.file("a.txt"), None);
    assert_eq!(code(chat.bridge().undo().await), "not_found");
}

#[tokio::test]
async fn a_no_and_a_file_changed_meanwhile_write_nothing() {
    let chat = chatting().await;
    chat.plan([writes("a.txt", "x"), says("Peki.")]);
    let (result, events) = chat.answer("Yaz", false).await;
    assert_eq!(result.unwrap(), "done");
    assert_eq!(states(&events), ["started", "denied"]);
    assert_eq!(chat.file("a.txt"), None);

    fs::write(chat.folder.0.join("b.txt"), "eski").unwrap();
    chat.plan([writes("b.txt", "yeni"), says("Peki.")]);
    let target = chat.folder.0.join("b.txt");
    let (_, events) = chat
        .send("Değiştir", async |bridge, event| {
            if event["type"] == "approval" {
                fs::write(&target, "kullanıcının yazdığı uzun metin").unwrap();
                bridge
                    .approval_answer(event["id"].as_u64().unwrap(), true)
                    .unwrap();
            }
        })
        .await;
    assert_eq!(states(&events), ["started", "failed"]);
    assert_eq!(
        chat.file("b.txt").as_deref(),
        Some("kullanıcının yazdığı uzun metin")
    );
}

#[tokio::test]
async fn a_stop_at_a_question_writes_nothing_and_the_next_message_works() {
    let chat = chatting().await;
    chat.plan([writes("a.txt", "x")]);
    let mut id = 0;
    let (result, _) = chat
        .send("Yaz", async |bridge, event| {
            if event["type"] == "approval" {
                id = event["id"].as_u64().unwrap();
                // Everything that would pull the ground away is refused.
                let sink: Sink = Arc::new(|_| true);
                let second = bridge.chat_send(Zeroizing::new("x".into()), sink).await;
                assert_eq!(code(second), "busy_chat");
                // The choice may change now; it counts from the next message.
                bridge.model_set(None).await.unwrap();
                assert_eq!(code(bridge.may_change_folder()), "busy_chat");
                assert_eq!(code(bridge.chat_new().await), "busy_chat");
                assert_eq!(code(bridge.undo().await), "busy_chat");
                assert_eq!(code(bridge.chat_forget().await), "busy_chat");
                assert_eq!(
                    code(bridge.settings_set(Some(false), None, None).await),
                    "busy_chat"
                );
                assert!(bridge.is_working());
                bridge.chat.gate.stop();
            }
        })
        .await;
    assert_eq!(result.unwrap(), "stopped");
    assert_eq!(code(chat.bridge().approval_answer(id, true)), "not_found");
    assert!(chat.bridge().chat_stop().await.is_none());
    assert!(!chat.bridge().is_working());
    assert_eq!(chat.file("a.txt"), None);

    let (result, events) = chat.ask("Devam").await;
    assert_eq!(result.unwrap(), "done");
    assert_eq!(text_of(&events), "Devam");
}

#[tokio::test]
async fn a_stop_while_a_tool_starts_writes_nothing() {
    let chat = chatting().await;
    chat.plan([writes("a.txt", "x")]);
    let gate = chat.bridge().chat.gate.clone();
    let asked = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&asked);
    let sink: Sink = Arc::new(move |event| {
        match event {
            ChatEvent::Tool { .. } => gate.stop(),
            ChatEvent::Approval { .. } => seen.store(true, Ordering::SeqCst),
            _ => {}
        }
        true
    });
    let end = chat
        .bridge()
        .chat_send(Zeroizing::new("Yaz".into()), sink)
        .await
        .unwrap();
    assert_eq!(end.ended, "stopped");
    assert!(!asked.load(Ordering::SeqCst));
    assert_eq!(chat.file("a.txt"), None);
}

#[tokio::test]
async fn a_stop_during_an_answer_ends_at_once() {
    let chat = chatting().await;
    chat.plan([says("geç").set_delay(Duration::from_secs(30))]);
    let sink: Sink = Arc::new(|_| true);
    let run = chat
        .bridge()
        .chat_send(Zeroizing::new("Selam".into()), sink);
    let stop = async {
        while chat.requests().await.is_empty() {
            tokio::task::yield_now().await;
        }
        chat.bridge().chat_stop().await
    };
    let (result, notice) = tokio::join!(run, stop);
    assert_eq!(result.unwrap().ended, "stopped");
    assert!(notice.is_none());
    assert_eq!(chat.ask("Devam").await.0.unwrap(), "done");
}

#[tokio::test]
async fn failures_carry_a_code_and_no_server_text() {
    let chat = chatting().await;
    for (answer, expected, times) in [
        (fails(401, "x"), "key_rejected", 1),
        (fails(402, "insufficient_credits"), "no_credit", 1),
        (fails(403, "terms_not_accepted"), "terms_required", 1),
        (fails(503, "execution_unknown"), "refused", 1),
        (fails(429, "rate_limited"), "busy", 4),
    ] {
        let before = chat.requests().await.len();
        chat.plan(std::iter::repeat_n(answer, times));
        let error = chat.ask("Selam").await.0.unwrap_err();
        assert_eq!(error.code, expected);
        assert!(!error.message.contains("gizli"), "{}", error.message);
        // Never more than the retry rules allow; `execution_unknown` once.
        assert_eq!(chat.requests().await.len() - before, times, "{expected}");
        lock(&chat.script).clear();
    }
}

#[tokio::test]
async fn no_personal_value_leaves_and_the_page_gets_it_back() {
    let chat = chatting().await;
    let number = identity_number();
    // Before the first message there is no session yet.
    chat.bridge().hide_add("Zümrüt Projesi").unwrap();
    assert!(chat.bridge().hide_list().active);
    assert_eq!(chat.bridge().hide_list().entries, ["Zümrüt Projesi"]);

    let question = format!("Kimlik {number}, konu Zümrüt Projesi.");
    let (_, events) = chat.ask(&question).await;
    assert_eq!(text_of(&events), question);
    let status = chat
        .bridge()
        .settings_set(Some(false), None, None)
        .await
        .unwrap();
    // Less protection waits for the next conversation.
    assert!(status.masking.next_chat);
    assert!(chat.bridge().hide_list().active);
    chat.ask(&question).await.0.unwrap();
    for request in chat.requests().await {
        assert!(!request.contains(&number), "{request}");
        assert!(!request.contains("Zümrüt"), "{request}");
    }

    chat.bridge().chat_new().await.unwrap();
    chat.ask(&question).await.0.unwrap();
    assert!(chat.requests().await.last().unwrap().contains(&number));
}

async fn history_on(chat: &Chatting) {
    let status = chat
        .bridge()
        .settings_set(None, None, Some(true))
        .await
        .unwrap();
    assert!(status.history.enabled);
}

fn saved_files(chat: &Chatting) -> usize {
    fs::read_dir(chat.app.folder.0.join("history")).map_or(0, |entries| {
        entries
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                let name = name.to_string_lossy();
                name.ends_with(".evh") || name.ends_with(".evs")
            })
            .count()
    })
}

#[tokio::test]
async fn saved_conversations_are_listed_opened_and_deleted() {
    let chat = chatting().await;
    chat.ask("kaydedilmeyen").await.0.unwrap();
    let list = chat.bridge().chat_list().await.unwrap();
    assert!(list.chats.is_empty() && list.current.is_none());
    assert_eq!(saved_files(&chat), 0);

    // Switched on in the middle: this conversation is saved too.
    history_on(&chat).await;
    let list = chat.bridge().chat_list().await.unwrap();
    assert_eq!(list.chats[0].title, "kaydedilmeyen");
    let first = list.current.unwrap();
    assert_eq!(first, list.chats[0].id);

    chat.bridge().chat_new().await.unwrap();
    assert!(chat.bridge().chat_list().await.unwrap().current.is_none());
    assert_eq!(saved_files(&chat), 2);
    chat.ask("ikinci\nsohbet").await.0.unwrap();
    let list = chat.bridge().chat_list().await.unwrap();
    let titles: Vec<_> = list.chats.iter().map(|chat| &*chat.title).collect();
    assert_eq!(titles, ["ikinci sohbet", "kaydedilmeyen"]);
    let second = list.current.unwrap();

    let opened = chat.bridge().chat_open(first.clone()).await.unwrap();
    let shown: Vec<_> = opened
        .turns
        .iter()
        .map(|line| (line.role, &*line.text))
        .collect();
    assert_eq!(
        shown,
        [("user", "kaydedilmeyen"), ("assistant", "kaydedilmeyen")]
    );
    assert!(opened.other_folder.is_none() && !opened.old_format);
    chat.ask("devamı").await.0.unwrap();
    let list = chat.bridge().chat_list().await.unwrap();
    assert_eq!(list.current.as_deref(), Some(&*first));
    assert_eq!(list.chats.len(), 2);

    for bad in ["../settings", "a/b", "", "A", "yok"] {
        assert_eq!(
            code(chat.bridge().chat_open(bad.into()).await),
            "not_found",
            "{bad}"
        );
        assert_eq!(
            code(chat.bridge().chat_delete(bad.into()).await),
            "not_found",
            "{bad}"
        );
    }

    assert!(!chat.bridge().chat_delete(second).await.unwrap().was_current);
    assert!(chat.bridge().chat_delete(first).await.unwrap().was_current);
    assert_eq!(saved_files(&chat), 0);
    let list = chat.bridge().chat_list().await.unwrap();
    assert!(list.chats.is_empty() && list.current.is_none());

    let audit = chat.app.folder.audit();
    for tool in ["set_history", "open_history", "delete_history"] {
        assert!(audit.contains(tool), "{tool}");
    }
    assert!(!audit.contains("kaydedilmeyen"));
}

#[tokio::test]
async fn forgetting_and_switching_off_stop_the_saving() {
    let chat = chatting().await;
    history_on(&chat).await;
    chat.ask("ilk").await.0.unwrap();
    chat.bridge().chat_forget().await.unwrap();
    // Going on with it does not bring it back.
    chat.ask("devam").await.0.unwrap();
    assert_eq!(saved_files(&chat), 0);

    chat.bridge().chat_new().await.unwrap();
    chat.ask("yeni").await.0.unwrap();
    assert_eq!(saved_files(&chat), 2);
    chat.bridge()
        .settings_set(None, None, Some(false))
        .await
        .unwrap();
    assert!(chat.bridge().chat_list().await.unwrap().current.is_none());
    chat.bridge().chat_new().await.unwrap();
    chat.ask("saklanmasın").await.0.unwrap();
    let list = chat.bridge().chat_list().await.unwrap();
    assert_eq!(list.chats.len(), 1);
    let kept = list.chats[0].id.clone();
    assert_eq!(code(chat.bridge().chat_open(kept).await), "refused");
}

#[tokio::test]
async fn nothing_is_saved_or_opened_once_the_administrator_forbids_it() {
    let mut chat = chatting().await;
    history_on(&chat).await;
    chat.ask("eski").await.0.unwrap();
    let id = chat.bridge().chat_list().await.unwrap().chats[0].id.clone();
    let policy = PolicyConfig::history_off_for_tests();
    chat.app.bridge.rules.history = Arc::new(move |choice| policy.history(choice));

    assert_eq!(
        code(chat.bridge().settings_set(None, None, Some(true)).await),
        "locked"
    );
    assert!(chat.bridge().chat_list().await.unwrap().chats.is_empty());
    assert_eq!(code(chat.bridge().chat_open(id.clone()).await), "locked");
    chat.bridge().chat_delete(id).await.unwrap();
}

#[tokio::test]
async fn forgetting_works_without_a_conversation() {
    let chat = chatting().await;
    chat.bridge().chat_forget().await.unwrap();
    assert!(chat.app.folder.audit().contains("delete_history"));
}

#[tokio::test]
async fn a_reloaded_page_owns_nothing() {
    let chat = chatting().await;
    chat.ask("eski soru").await.0.unwrap();
    chat.plan([writes("a.txt", "x")]);
    let (result, _) = chat
        .send("Yaz", async |bridge, event| {
            if event["type"] == "approval" {
                bridge.page_reset();
            }
        })
        .await;
    assert_eq!(result.unwrap(), "stopped");
    assert_eq!(chat.file("a.txt"), None);

    chat.ask("yeni soru").await.0.unwrap();
    assert!(!chat.requests().await.last().unwrap().contains("eski soru"));
}

#[tokio::test]
async fn a_new_folder_starts_over_and_the_same_one_does_not() {
    let chat = chatting().await;
    chat.ask("eski soru").await.0.unwrap();
    chat.bridge()
        .folder_set(chat.folder.0.clone())
        .await
        .unwrap();
    chat.ask("ikinci").await.0.unwrap();
    assert!(chat.requests().await.last().unwrap().contains("eski soru"));

    let other = Folder::new();
    fs::create_dir_all(&other.0).unwrap();
    chat.bridge().folder_set(other.0.clone()).await.unwrap();
    chat.ask("üçüncü").await.0.unwrap();
    assert!(!chat.requests().await.last().unwrap().contains("eski soru"));
}

#[tokio::test]
async fn removing_the_key_ends_the_run_and_the_conversation() {
    let chat = chatting().await;
    chat.plan([writes("a.txt", "x")]);
    let sink_gate = chat.bridge().chat.gate.clone();
    let delete = async {
        while !lock(&sink_gate.0)
            .run
            .as_ref()
            .is_some_and(|run| !run.waiting.is_empty())
        {
            tokio::task::yield_now().await;
        }
        chat.bridge().key_delete().await.unwrap();
    };
    let ((result, _), ()) = tokio::join!(chat.ask("Yaz"), delete);
    assert_eq!(result.unwrap(), "stopped");
    assert_eq!(chat.file("a.txt"), None);
    assert_eq!(code(chat.ask("Selam").await.0), "not_signed_in");
}

#[tokio::test]
async fn bad_input_is_refused_before_anything_is_sent() {
    let chat = chatting().await;
    assert_eq!(code(chat.ask("   ").await.0), "refused");
    assert_eq!(
        code(chat.ask(&"a".repeat(MAX_TEXT_BYTES + 1)).await.0),
        "refused"
    );
    assert_eq!(
        code(chat.bridge().model_set(Some("a\nb".into())).await),
        "refused"
    );
    assert!(chat.requests().await.is_empty());

    let server = MockServer::start().await;
    let empty = app(&server);
    let sink: Sink = Arc::new(|_| true);
    let result = empty
        .bridge
        .chat_send(Zeroizing::new("x".into()), sink)
        .await;
    assert_eq!(code(result), "no_folder");
}

#[tokio::test]
async fn a_changed_proxy_password_gives_the_open_conversation_a_new_client() {
    let mut chat = chatting().await;
    chat.ask("eski soru").await.0.unwrap();
    let other = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(says("yeni istemciden"))
        .mount(&other)
        .await;
    let url = format!("{}/v1", other.uri());
    chat.app.bridge.connect = Arc::new(move |key| {
        Ok(evren_client::client::EvrenClient::for_loopback(&url, key).expect("loopback mock"))
    });
    for save in [true, false] {
        if save {
            let secret = |text: &str| Zeroizing::new(text.to_owned());
            chat.bridge()
                .proxy_save(secret("kullanici"), secret("parola"))
                .await
                .unwrap();
        } else {
            chat.bridge().proxy_delete().await.unwrap();
        }
        let (_, events) = chat.ask("yeni soru").await;
        assert_eq!(text_of(&events), "yeni istemciden");
    }
    // The conversation is still there.
    let sent = other.received_requests().await.unwrap();
    assert!(String::from_utf8_lossy(&sent[0].body).contains("eski soru"));
}

#[tokio::test]
async fn the_proxy_password_is_not_changed_under_a_run() {
    let chat = chatting().await;
    chat.plan([writes("a.txt", "x")]);
    chat.send("Yaz", async |bridge, event| {
        if event["type"] == "approval" {
            let secret = |text: &str| Zeroizing::new(text.to_owned());
            let saved = bridge.proxy_save(secret("a"), secret("b")).await;
            assert_eq!(code(saved), "busy_chat");
            assert_eq!(code(bridge.proxy_delete().await), "busy_chat");
            bridge.chat.gate.stop();
        }
    })
    .await
    .0
    .unwrap();
    assert!(chat.app.proxy.saved().is_none());
}

#[test]
fn a_screen_step_names_its_program_for_the_indicator() {
    let shown = |tool, target| {
        screen_use(tool, target).map(|used| json!({"kind": used.kind, "program": used.program}))
    };
    assert_eq!(
        shown("screen_read", "defter.exe"),
        Some(json!({"kind": "read", "program": "defter.exe"}))
    );
    assert_eq!(
        shown("screen_read", screen::LIST_TARGET),
        Some(json!({"kind": "read", "program": null}))
    );
    assert_eq!(
        shown("screen_act", "defter.exe: yazma"),
        Some(json!({"kind": "act", "program": "defter.exe"}))
    );
    assert_eq!(shown("read_file", "defter.exe"), None);
}

#[tokio::test]
async fn switching_the_helper_off_ends_only_a_run_that_uses_the_screen() {
    let chat = chatting().await;
    let gate = chat.bridge().chat.gate.clone();
    let (run, stop) = gate.begin(Arc::new(|_| true)).unwrap();

    // Turning it on widens what the agent may do: not during a run.
    let on = chat.bridge().screen_set(true).await;
    assert_eq!(code(on), "busy_chat");
    chat.bridge().screen_set(false).await.unwrap();
    assert!(!*stop.borrow());

    gate.set_on_screen(run.serial, true);
    chat.bridge().screen_set(false).await.unwrap();
    assert!(*stop.borrow());
}

/// The child that parses documents for the tests of this program.
#[test]
fn parser_child() {
    evren_core::parser::testing::serve_if_child();
}

/// What a ready-made skill promises to leave behind.
enum Promise {
    /// A document of this name, written with `word_create` or `table_create`.
    Document(&'static str),
    /// No document: it records what the user told about themselves.
    Memory,
}

/// Every ready-made skill, as the desktop app loads it, ends in what it
/// promises, asked about first and readable afterwards. A new skill fails the
/// test until it has a line here.
#[tokio::test]
async fn every_ready_made_skill_leads_to_what_it_promises() {
    use Promise::{Document, Memory};
    let cases = [
        ("beni-tani", Memory),
        ("bep", Document("bep-taslagi.docx")),
        ("dilekce", Document("dilekce.docx")),
        ("not-cizelgesi", Document("not-cizelgesi.xlsx")),
        ("resmi-yazi", Document("resmi-yazi.docx")),
        ("toplanti-karar", Document("toplanti-karar.docx")),
        ("tutanak", Document("tutanak.docx")),
    ];

    evren_core::parser::testing::use_test_child("bridge::chat::tests::parser_child");
    let chat = chatting().await;
    let listed = chat.bridge().skills().await.unwrap();
    let mut built_in: Vec<&str> = listed
        .skills
        .iter()
        .filter(|skill| skill.source == "builtIn")
        .map(|skill| skill.name.as_str())
        .collect();
    built_in.sort_unstable();
    assert_eq!(
        built_in,
        cases.iter().map(|case| case.0).collect::<Vec<_>>()
    );
    chat.bridge()
        .settings_set(None, Some(true), None)
        .await
        .unwrap();

    for (name, promise) in cases {
        let sentence = format!("Deneme örneği: {name}");
        let (write, read, asked_for) = match promise {
            Document(file) if file.ends_with(".docx") => (
                calls(
                    "word_create",
                    json!({"path": file, "blocks": [
                        {"type": "heading", "level": 1, "text": "Örnek"},
                        {"type": "paragraph", "text": sentence},
                    ]}),
                ),
                calls("word_read", json!({"path": file})),
                Some(file),
            ),
            Document(file) => (
                calls(
                    "table_create",
                    json!({"path": file, "sheets": [{"name": "Notlar",
                        "header": ["Açıklama", "1. Sınav"], "rows": [[sentence, 80]]}]}),
                ),
                calls("table_read", json!({"path": file})),
                Some(file),
            ),
            Memory => (
                calls(
                    "save_memory",
                    json!({"section": "about_me", "text": sentence}),
                ),
                calls("read_memory", json!({"section": "about_me"})),
                None,
            ),
        };
        chat.bridge().chat_new().await.unwrap();
        let before = chat.requests().await.len();
        chat.plan([
            calls("skill", json!({"name": name})),
            write,
            read,
            says("Hazır."),
        ]);
        let (result, events) = chat.answer("Örnek bir tane hazırla", true).await;
        assert_eq!(result.unwrap(), "done", "{name}");
        assert_eq!(
            states(&events),
            ["started", "done", "started", "done", "started", "done"],
            "{name}"
        );
        let asked: Vec<&Value> = events
            .iter()
            .filter(|event| event["type"] == "approval")
            .collect();
        assert_eq!(asked.len(), 1, "{name}: {asked:?}");
        assert_eq!(asked[0]["level"], "write", "{name}");
        if let Some(file) = asked_for {
            assert_eq!(asked[0]["target"], file);
            let bytes = fs::read(chat.folder.0.join(file)).unwrap();
            assert!(bytes.starts_with(b"PK"), "{name}");
        }

        let sent = chat.requests().await.split_off(before);
        assert_eq!(sent.len(), 4, "{name}");
        let results = |body: &str| -> Vec<String> {
            serde_json::from_str::<Value>(body).unwrap()["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "tool")
                .map(|message| message["content"].as_str().unwrap().to_owned())
                .collect()
        };
        assert!(
            results(&sent[1])[0].starts_with(&format!("# Skill: {name}\n")),
            "{name}"
        );
        let read_back = results(&sent[3]).pop().unwrap();
        assert!(read_back.contains(&sentence), "{name}: {read_back}");
    }
}

const OFFERED: [(&str, bool); 3] = [("a", true), ("glm-5.3", true), ("yazar", false)];

#[tokio::test]
async fn a_model_is_picked_kept_and_used_from_the_next_message() {
    let chat = chatting().await;
    chat.list(&OFFERED);
    let choice = serde_json::to_value(chat.bridge().model_choice().await.unwrap()).unwrap();
    assert_eq!(
        choice,
        json!({"chosen": null, "automatic": "glm-5.3", "models": [{"id": "a"}, {"id": "glm-5.3"}]})
    );
    for refused in ["yazar", "yok", "", "a\nb"] {
        let result = chat.bridge().model_set(Some(refused.into())).await;
        assert_eq!(code(result), "refused", "{refused:?}");
    }
    assert_eq!(chat.saved_model(), None);
    chat.ask("ilk soru").await.0.unwrap();

    // Picked while an answer is under way: that answer goes on as it began.
    chat.plan([writes("a.txt", "x"), says("Yazdım.")]);
    let (result, _) = chat
        .send("Yaz", async |bridge, event| {
            if event["type"] == "approval" {
                bridge.model_set(Some("a".into())).await.unwrap();
                bridge
                    .approval_answer(event["id"].as_u64().unwrap(), true)
                    .unwrap();
            }
        })
        .await;
    result.unwrap();
    assert_eq!(chat.saved_model().as_deref(), Some("a"));
    chat.ask("ikinci").await.0.unwrap();
    chat.bridge().model_set(None).await.unwrap();
    chat.ask("üçüncü").await.0.unwrap();
    assert_eq!(
        chat.asked_models().await,
        ["glm-5.3", "glm-5.3", "glm-5.3", "a", "glm-5.3"]
    );
    // The conversation stayed the same one.
    assert!(chat.requests().await.last().unwrap().contains("ilk soru"));
    assert!(chat.app.folder.audit().contains("set_model"));
}

#[tokio::test]
async fn a_refused_model_is_given_up_and_nothing_is_sent_again() {
    let chat = chatting().await;
    chat.list(&OFFERED);
    chat.ask("ilk").await.0.unwrap();
    chat.pick("a").await;

    // Unknown outcome: not the model's fault, and never a second try.
    chat.plan([fails(503, "execution_unknown")]);
    assert_eq!(code(chat.ask("belirsiz").await.0), "refused");
    // A bad request about something else keeps the pick.
    chat.plan([fails(400, "bad_request")]);
    assert_eq!(code(chat.ask("uzun").await.0), "unexpected");
    assert_eq!(chat.saved_model().as_deref(), Some("a"));
    // A proxy or filter can answer 403 or 404 while the model is still there.
    for status in [403, 404] {
        chat.plan([fails(status, "blocked")]);
        assert_eq!(code(chat.ask("engel").await.0), "unexpected", "{status}");
    }
    // Nor is the pick given up when the list cannot be read.
    *lock(&chat.listed) = None;
    chat.plan([fails(404, "blocked")]);
    assert_eq!(code(chat.ask("engel").await.0), "unexpected");
    assert_eq!(chat.saved_model().as_deref(), Some("a"));

    chat.list(&[("glm-5.3", true)]);
    chat.plan([fails(404, "model_not_found")]);
    assert_eq!(code(chat.ask("yine").await.0), "model_gone");
    assert_eq!(chat.saved_model(), None);
    assert_eq!(chat.requests().await.len(), 7);
    chat.ask("sonra").await.0.unwrap();
    assert_eq!(chat.asked_models().await.last().unwrap(), "glm-5.3");
}

#[tokio::test]
async fn a_model_that_left_the_list_is_reported_once() {
    let chat = chatting().await;
    chat.list(&OFFERED);
    chat.pick("a").await;
    chat.list(&[("glm-5.3", true)]);
    let (result, events) = chat.ask("ilk").await;
    result.unwrap();
    let resets = |events: &[Value]| {
        events
            .iter()
            .filter(|event| event["type"] == "modelReset")
            .count()
    };
    assert_eq!(resets(&events), 1);
    assert_eq!(chat.saved_model(), None);
    assert_eq!(resets(&chat.ask("ikinci").await.1), 0);
    assert_eq!(chat.asked_models().await, ["glm-5.3", "glm-5.3"]);
}

#[tokio::test]
async fn a_gone_model_is_not_used_when_it_cannot_be_forgotten() {
    let chat = chatting().await;
    chat.list(&OFFERED);
    chat.pick("a").await;
    // A folder where the lock file goes: no choice can be saved.
    let lock_file = chat.app.folder.0.join("settings.lock");
    let _ = fs::remove_file(&lock_file);
    fs::create_dir(&lock_file).unwrap();
    chat.list(&[("glm-5.3", true)]);
    chat.ask("ilk").await.0.unwrap();
    chat.ask("ikinci").await.0.unwrap();
    assert_eq!(chat.saved_model().as_deref(), Some("a"));
    assert_eq!(chat.asked_models().await, ["glm-5.3", "glm-5.3"]);
}

#[tokio::test]
async fn without_the_list_the_saved_model_still_works() {
    let chat = chatting().await;
    chat.list(&OFFERED);
    chat.pick("a").await;
    *lock(&chat.listed) = None;
    let choice = chat.bridge().model_choice().await.unwrap();
    assert_eq!(choice.chosen.as_deref(), Some("a"));
    assert!(choice.models.is_empty() && choice.automatic.is_none());
    chat.ask("ilk").await.0.unwrap();
    assert_eq!(chat.asked_models().await, ["a"]);
    assert_eq!(chat.saved_model().as_deref(), Some("a"));
}
