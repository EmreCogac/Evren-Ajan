//! Masking between the agent and the model.
//!
//! Only the wire sees placeholders: the agent loop, the tools, the approval
//! question, the screen and the saved history all work with real values.
//!
//! The mapping lives in memory until [`MaskedModel::reset`], so the same
//! history is sent as the same bytes on every turn, and also after it was
//! loaded again. A value first found late in a conversation is also masked
//! where it appeared earlier.
//!
//! The user's own list ([`MaskedModel::hide`]) belongs to the program run, not
//! to one conversation: [`MaskedModel::reset`] keeps it, so a new chat does not
//! silently send the names again. The list itself is never saved; only the chat
//! history keeps the names inside an encrypted conversation, to hide them again
//! when it is opened. Every request masks the
//! whole history again, so a new entry also hides earlier messages from then on
//! (what was already sent cannot be taken back), and a removed one is sent
//! readable again, earlier messages included. Either change alters the bytes
//! from the first affected message, which costs the prompt cache once.
//!
//! The tool definitions are not messages. The only part of them that comes from
//! the user's own files is the skill catalogue (see `with_skills`),
//! which the list reaches in the same way and at the same moment.

use std::{
    borrow::Cow,
    collections::HashSet,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use evren_masking::{
    engine::{Session, StreamRestorer},
    hide::{Added, HideError, HideList},
};
use serde_json::Value;

use crate::{
    agent::{ChatModel, Delta, ModelError, ModelTurn},
    context::{DEFAULT_CONTEXT_BYTES, fit},
    message::{Message, ToolCall},
    skills::{Catalogue, SkillSet},
};

/// Added to the system message. It must never change between turns.
const NOTE: &str = "\n\n## Gizlenen bilgiler\nKimlik numarası, IBAN, telefon ve e-posta gibi kişisel veriler sana gönderilmeden önce çift köşeli parantezli kodlarla değiştirilir; kodlar TCKN, IBAN, TELEFON, EPOSTA, METIN ya da GIZLI ile başlar; GIZLI kodları kullanıcının gizlediği ad gibi sözcüklerdir. Her kod tek bir değerin yerini tutar, aynı sözcüğün farklı yazılışları ayrı kodlarda olabilir. Koda Türkçe ek gerekiyorsa kesme işaretiyle kodun dışına yaz. Bu değeri yazman veya bir araca vermen gerekiyorsa kodu hiç değiştirmeden ve eksiksiz kopyala; program gerçek değeri kendisi koyar. Yeni kod uydurma ve gizlenen değeri tahmin etmeye çalışma.";
const DAMAGED: &str = "Araç çalıştırılmadı: yazdıklarında gerçek değere çevrilemeyen, değiştirilmiş ya da uydurulmuş bir gizli bilgi kodu var. Kodu sana verildiği gibi, çift köşeli parantezleriyle ve eksiksiz yazıp tekrar dene.";
const TOO_LARGE: &str = "Bu istek modele sığmayacak kadar büyük. Yeni bir sohbet başlat ya da daha küçük parçalar iste.";

/// Whether the user's list is in effect, for the interface to show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HideStatus {
    /// Masking is switched off: the list hides nothing.
    Off,
    Empty,
    Hiding(usize),
}

/// The user's own words to hide. Clones share one list, so it can outlive a
/// model and be filled before there is one.
#[derive(Clone, Default)]
pub struct HiddenWords(Arc<Mutex<HideList>>);

impl HiddenWords {
    pub fn add(&self, entry: &str) -> Result<Added, HideError> {
        lock(&self.0).add(entry)
    }

    /// Takes an entry off the list. False if it was not on it.
    pub fn remove(&self, entry: &str) -> bool {
        lock(&self.0).remove(entry)
    }

    pub fn clear(&self) {
        lock(&self.0).clear();
    }

    /// Adds every entry, or none if one does not fit.
    pub(crate) fn add_all(&self, entries: &[String]) -> Result<(), HideError> {
        let mut list = lock(&self.0);
        let mut added = Vec::new();
        for entry in entries {
            match list.add(entry) {
                Ok(result) if result.new => added.push(entry),
                Ok(_) => {}
                Err(error) => {
                    for entry in added {
                        list.remove(entry);
                    }
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn with_list<T>(&self, read: impl FnOnce(&HideList) -> T) -> T {
        read(&lock(&self.0))
    }

    /// The list, only for showing it to the user.
    pub fn entries(&self) -> Vec<String> {
        lock(&self.0).entries().map(str::to_owned).collect()
    }
}

/// A [`ChatModel`] that never lets the wrapped one see personal data.
pub struct MaskedModel<M> {
    inner: M,
    enabled: bool,
    context_bytes: usize,
    /// Made at the first request of a conversation.
    session: Mutex<Option<Session>>,
    /// The user's own words to hide. Locked after `session`, never before.
    hidden: HiddenWords,
    /// What the list must also reach in the tool definitions.
    skills: Option<Catalogue>,
    /// Ids of the calls in the latest answer that must not run.
    refused: Mutex<HashSet<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<M: ChatModel> MaskedModel<M> {
    /// With `enabled` false everything passes through unchanged.
    pub fn new(inner: M, enabled: bool) -> Self {
        Self {
            inner,
            enabled,
            context_bytes: DEFAULT_CONTEXT_BYTES,
            session: Mutex::default(),
            hidden: HiddenWords::default(),
            skills: None,
            refused: Mutex::default(),
        }
    }

    /// The limit for the masked request. Use the same value as the agent's.
    pub fn with_context_bytes(mut self, context_bytes: usize) -> Self {
        self.context_bytes = context_bytes;
        self
    }

    /// Uses a list kept by the caller instead of an empty one of its own.
    pub fn with_hidden_words(mut self, hidden: HiddenWords) -> Self {
        self.hidden = hidden;
        self
    }

    /// The skills whose names and descriptions the tool definitions carry.
    pub(crate) fn with_skills(mut self, skills: SkillSet) -> Self {
        self.skills = Some(Catalogue::new(skills));
        self
    }

    pub(crate) fn inner_mut(&mut self) -> &mut M {
        &mut self.inner
    }

    pub fn inner(&self) -> &M {
        &self.inner
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Turns masking on or off from the next request on. Turning it on is safe
    /// at any time; turn it off only between conversations.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Hides `entry` from the next request on. Check [`MaskedModel::hide_status`]:
    /// with masking off the entry is kept but hides nothing.
    pub fn hide(&self, entry: &str) -> Result<Added, HideError> {
        self.hidden.add(entry)
    }

    /// Takes an entry off the list. False if it was not on it.
    pub fn unhide(&self, entry: &str) -> bool {
        self.hidden.remove(entry)
    }

    pub fn clear_hidden(&self) {
        self.hidden.clear();
    }

    /// The list, only for showing it to the user.
    pub fn hidden_entries(&self) -> Vec<String> {
        self.hidden.entries()
    }

    pub fn hide_status(&self) -> HideStatus {
        match lock(&self.hidden.0).len() {
            _ if !self.enabled => HideStatus::Off,
            0 => HideStatus::Empty,
            count => HideStatus::Hiding(count),
        }
    }

    /// Forgets the mapping, but not the user's list. Call it when another
    /// conversation starts or a saved one is loaded.
    pub fn reset(&self) {
        *lock(&self.session) = None;
        lock(&self.refused).clear();
    }

    fn mask_request(&self, messages: &[Message]) -> Vec<Message> {
        let mut guard = lock(&self.session);
        let hidden = lock(&self.hidden.0);
        let session = guard.get_or_insert_with(|| Session::seeded(&seed(messages, &hidden)));
        // A value found in a later message must also be hidden in an earlier
        // one, so mask again until a pass finds nothing new.
        loop {
            let known = session.value_count();
            let masked: Vec<Message> = messages
                .iter()
                .map(|message| mask_message(session, &hidden, message))
                .collect();
            if session.value_count() == known {
                return annotate(masked);
            }
        }
    }

    /// Restores the answer and notes the calls that carry a damaged code.
    fn restore_turn(&self, turn: &mut ModelTurn, request: &[Message]) {
        let mut guard = lock(&self.session);
        let session = guard.get_or_insert_with(Session::new);
        let mut sent = String::new();
        for message in request {
            if let Message::Context { content }
            | Message::User { content }
            | Message::Tool { content, .. } = message
            {
                sent.push_str(content);
                sent.push('\n');
            }
        }
        let mut refused = lock(&self.refused);
        for call in &mut turn.tool_calls {
            if any_string(&call.arguments, &|text| {
                session.has_damaged_placeholder(text, &sent)
            }) {
                refused.insert(call.id.clone());
            }
            session.restore_json(&mut call.arguments);
        }
        turn.text = session.restore(&turn.text);
    }
}

/// What the conversation's placeholders are derived from: its first question,
/// without the personal data in it.
fn seed(messages: &[Message], hidden: &HideList) -> String {
    let first = messages.iter().find_map(|message| match message {
        Message::User { content } => Some(content.as_str()),
        _ => None,
    });
    Session::seeded("").mask_hiding(first.unwrap_or_default(), hidden)
}

/// Explains the placeholders in the system message.
fn annotate(mut messages: Vec<Message>) -> Vec<Message> {
    if let Some(Message::System { content }) = messages.first_mut() {
        content.push_str(NOTE);
    }
    messages
}

fn mask_message(session: &mut Session, hidden: &HideList, message: &Message) -> Message {
    match message {
        Message::System { content } => Message::system(session.mask_hiding(content, hidden)),
        Message::User { content } => Message::user(session.mask_hiding(content, hidden)),
        Message::Context { content } => Message::Context {
            content: session.mask_hiding(content, hidden),
        },
        Message::Assistant {
            content,
            tool_calls,
        } => Message::Assistant {
            content: content
                .as_deref()
                .map(|text| session.mask_hiding(text, hidden)),
            tool_calls: tool_calls
                .iter()
                .map(|call| ToolCall {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    arguments: mask_json(session, hidden, &call.arguments),
                })
                .collect(),
        },
        Message::Tool {
            tool_call_id,
            content,
        } => Message::tool_result(tool_call_id.clone(), session.mask_hiding(content, hidden)),
    }
}

/// Masks strings, keys and numbers, however deeply nested.
fn mask_json(session: &mut Session, hidden: &HideList, value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(session.mask_hiding(text, hidden)),
        Value::Number(number) => {
            let text = number.to_string();
            let masked = session.mask_hiding(&text, hidden);
            if masked == text {
                value.clone()
            } else {
                Value::String(masked)
            }
        }
        Value::Array(items) => items
            .iter()
            .map(|item| mask_json(session, hidden, item))
            .collect(),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| {
                    (
                        session.mask_hiding(key, hidden),
                        mask_json(session, hidden, item),
                    )
                })
                .collect(),
        ),
        Value::Null | Value::Bool(_) => value.clone(),
    }
}

fn any_string(value: &Value, test: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => test(text),
        Value::Array(items) => items.iter().any(|item| any_string(item, test)),
        Value::Object(map) => map
            .iter()
            .any(|(key, item)| test(key) || any_string(item, test)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

impl<M: ChatModel> ChatModel for MaskedModel<M> {
    async fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Result<ModelTurn, ModelError> {
        lock(&self.refused).clear();
        if !self.enabled {
            return self.inner.complete(messages, tools_json, on_delta).await;
        }
        let masked = self.mask_request(messages);
        let tools_json = match &self.skills {
            Some(skills) => skills.hiding(tools_json, &lock(&self.hidden.0)),
            None => Cow::Borrowed(tools_json),
        };
        // Placeholders can be longer than what they replace.
        let request = fit(&masked, tools_json.len(), self.context_bytes)
            .map_err(|_| ModelError(TOO_LARGE))?;

        let mut text = StreamRestorer::new();
        let mut reasoning = StreamRestorer::new();
        let result = self
            .inner
            .complete(&request, &tools_json, &mut |delta| {
                let mut guard = lock(&self.session);
                let session = guard.get_or_insert_with(Session::new);
                match delta {
                    Delta::Text(piece) => {
                        let ready = text.push(session, piece);
                        if !ready.is_empty() {
                            on_delta(Delta::Text(&ready));
                        }
                    }
                    Delta::Reasoning(piece) => {
                        let ready = reasoning.push(session, piece);
                        if !ready.is_empty() {
                            on_delta(Delta::Reasoning(&ready));
                        }
                    }
                }
            })
            .await;
        {
            let mut guard = lock(&self.session);
            let session = guard.get_or_insert_with(Session::new);
            let held = reasoning.finish(session);
            if !held.is_empty() {
                on_delta(Delta::Reasoning(&held));
            }
            let held = text.finish(session);
            if !held.is_empty() {
                on_delta(Delta::Text(&held));
            }
        }
        let mut turn = result?;
        self.restore_turn(&mut turn, &request);
        Ok(turn)
    }

    fn refusal(&self, call: &ToolCall) -> Option<&'static str> {
        lock(&self.refused).contains(&call.id).then_some(DAMAGED)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use evren_client::{
        auth::ApiKey,
        client::EvrenClient,
        keystore::{HistoryKey, KeyStoreError},
    };
    use evren_policy::approval::UserDecision;
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::{
        agent::{
            Agent, AgentEvent,
            testing::{Always, FakeModel, calls, says},
        },
        evren::EvrenModel,
        history::{HistoryStore, KeyVault, SessionId},
        registry::ToolRegistry,
        tools::{
            read::{ListFiles, ReadFile},
            testing::Sandbox,
            write::{WriteContext, WriteFile},
        },
    };

    // Made-up values that pass the checksums.
    const TCKN: &str = "10000000146";
    const IBAN: &str = "TR330006100519786457841326";
    const PHONE: &str = "05321234567";
    const EMAIL: &str = "ali@example.com";
    const SECRETS: [&str; 4] = [TCKN, "0006100519786457841326", "5321234567", EMAIL];

    fn assert_clean(text: &str) {
        for secret in SECRETS {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }

    fn registry(sandbox: &Sandbox) -> ToolRegistry {
        let mut registry = ToolRegistry::new();
        let files = sandbox.context.clone();
        registry
            .register(Box::new(ListFiles(files.clone())))
            .unwrap();
        registry
            .register(Box::new(ReadFile(files.clone())))
            .unwrap();
        registry
            .register(Box::new(WriteFile(WriteContext::new(files))))
            .unwrap();
        registry
    }

    /// The first placeholder of a kind in a request body.
    fn placeholder(body: &str, label: &str) -> String {
        let start = body.find(&format!("[[{label}_1_")).expect(label);
        let len = body[start..].find("]]").unwrap() + 2;
        body[start..start + len].to_owned()
    }

    fn stream(deltas: &[Value], finish: &str) -> ResponseTemplate {
        let mut body = String::new();
        for delta in deltas {
            let chunk = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
            body.push_str(&format!("data: {chunk}\n\n"));
        }
        let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
        body.push_str(&format!("data: {end}\n\ndata: [DONE]\n\n"));
        ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
    }

    fn tool_call(id: &str, name: &str, arguments: Value) -> ResponseTemplate {
        stream(
            &[
                json!({"tool_calls": [{"index": 0, "id": id, "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()}}]}),
            ],
            "tool_calls",
        )
    }

    /// Plays a model that only ever uses the placeholders it was given.
    fn script(turn: usize, body: &str) -> ResponseTemplate {
        match turn {
            0 => tool_call("c0", "list_files", json!({})),
            1 => tool_call("c1", "read_file", json!({"path": "liste.txt"})),
            2 => {
                let content = format!(
                    "{};{};{};{}",
                    placeholder(body, "TCKN"),
                    placeholder(body, "IBAN"),
                    placeholder(body, "TELEFON"),
                    placeholder(body, "EPOSTA"),
                );
                tool_call(
                    "c2",
                    "write_file",
                    json!({"path": "kopya.txt", "content": content}),
                )
            }
            3 => {
                let id = placeholder(body, "TCKN");
                let (first, second) = id.split_at(5);
                stream(
                    &[
                        json!({"reasoning": format!("bak {first}")}),
                        json!({"content": "Kimlik: "}),
                        json!({"content": first}),
                        json!({"reasoning": second}),
                        json!({"content": format!("{second} [")}),
                    ],
                    "stop",
                )
            }
            _ => stream(&[json!({"content": "Tamam."})], "stop"),
        }
    }

    async fn gateway() -> MockServer {
        let server = MockServer::start().await;
        let turn = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(move |request: &Request| {
                script(
                    turn.fetch_add(1, Ordering::SeqCst),
                    &String::from_utf8_lossy(&request.body),
                )
            })
            .mount(&server)
            .await;
        server
    }

    fn evren(server: &MockServer) -> EvrenModel {
        let client = EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test").unwrap(),
        )
        .unwrap();
        EvrenModel::new(client, "model")
    }

    async fn bodies(server: &MockServer) -> Vec<Value> {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn nothing_personal_leaves_and_the_files_get_the_real_values() {
        let sandbox = Sandbox::new();
        sandbox.write(
            "liste.txt",
            format!("{TCKN},{IBAN},{PHONE},{EMAIL}\nek{PHONE}ek\n").as_bytes(),
        );
        sandbox.write(&format!("{EMAIL}.txt"), b"x");
        let server = gateway().await;
        let agent = |server: &MockServer| {
            Agent::new(
                MaskedModel::new(evren(server), true),
                Always(UserDecision::Approved),
                registry(&sandbox),
            )
        };

        let mut first = agent(&server);
        let mut shown = String::new();
        let mut thought = String::new();
        let question = format!("{TCKN} ve {PHONE} için {IBAN} {EMAIL} kayıtlarını kopyala");
        first
            .run(&question, &mut |event: AgentEvent<'_>| match event {
                AgentEvent::Text(text) => shown.push_str(text),
                AgentEvent::Reasoning(text) => thought.push_str(text),
                _ => {}
            })
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(sandbox.path("kopya.txt")).unwrap(),
            format!("{TCKN};{IBAN};{PHONE};{EMAIL}")
        );
        assert_eq!(shown, format!("Kimlik: {TCKN} ["));
        assert_eq!(thought, format!("bak {TCKN}"));
        assert!(first.history()[0] == Message::user(question.clone()));
        first
            .run(
                &format!("kayit{TCKN}x ve 532 123 45 67"),
                &mut |_: AgentEvent<'_>| {},
            )
            .await
            .unwrap();

        // A conversation loaded again, in a new process as far as masking goes.
        let mut second = agent(&server);
        second.restore(first.history().to_vec());
        second
            .run("devam", &mut |_: AgentEvent<'_>| {})
            .await
            .unwrap();

        let sent = bodies(&server).await;
        assert_eq!(sent.len(), 6);
        for body in &sent {
            assert_clean(&body.to_string());
            assert_eq!(body["tools"], sent[0]["tools"]);
            assert_eq!(body["messages"][0], sent[0]["messages"][0]);
        }
        // Within one session earlier entries are sent as the same bytes.
        for pair in sent[..5].windows(2) {
            let (old, new) = (&pair[0]["messages"], &pair[1]["messages"]);
            let old = old.as_array().unwrap();
            assert_eq!(&new.as_array().unwrap()[..old.len()], &old[..]);
        }
    }

    #[tokio::test]
    async fn an_altered_placeholder_never_reaches_a_file() {
        for damaged in ["[TCKN_1]", "[[TCKN_9_zzzz]]", "TCKN_1"] {
            let sandbox = Sandbox::new();
            let model = FakeModel::new(vec![
                calls("write_file", json!({"path": "a.txt", "content": damaged})),
                says("Tamam."),
            ]);
            let mut agent = Agent::new(
                MaskedModel::new(model, true),
                Always(UserDecision::Approved),
                registry(&sandbox),
            );
            agent
                .run(&format!("{TCKN} yaz"), &mut |_: AgentEvent<'_>| {})
                .await
                .unwrap();
            assert!(!sandbox.path("a.txt").exists(), "{damaged}");
            assert!(
                agent.history()[2]
                    == Message::tool_result("call-write_file", format!("Hata: {DAMAGED}"))
            );
        }
    }

    #[tokio::test]
    async fn a_look_alike_from_the_user_is_written_as_it_is() {
        let sandbox = Sandbox::new();
        let model = FakeModel::new(vec![
            calls(
                "write_file",
                json!({"path": "a.txt", "content": "[[TCKN_1]]"}),
            ),
            says("Tamam."),
        ]);
        let mut agent = Agent::new(
            MaskedModel::new(model, true),
            Always(UserDecision::Approved),
            registry(&sandbox),
        );
        agent
            .run("[[TCKN_1]] yaz", &mut |_: AgentEvent<'_>| {})
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(sandbox.path("a.txt")).unwrap(),
            "[[TCKN_1]]"
        );
    }

    /// The text as a reader would understand it.
    fn readable(body: &str) -> String {
        let mut text = body
            .replace("\\\\", "\\")
            .replace("\\u0031", "1")
            .replace("\\u0040", "@")
            .replace("\\/", "/");
        for (wide, digit) in "０１２３４５６７８９".chars().zip('0'..='9') {
            text = text.replace(wide, &digit.to_string());
        }
        text.chars()
            .filter(|c| !" \u{a0}\u{200b}_-".contains(*c))
            .collect()
    }

    #[tokio::test]
    async fn disguised_and_shortened_values_do_not_leave() {
        let sandbox = Sandbox::new();
        sandbox.write(
            "veri.json",
            br#"{"no":"\u0031\u0030000000146","posta":"ali\u0040example.com","a":"TR33\/x"}"#,
        );
        // One line, longer than a result may be, cut inside an identity number.
        sandbox.write(
            "uzun.txt",
            format!("{}{TCKN} {TCKN}", "a ".repeat(29_995)).as_bytes(),
        );
        sandbox.write("ali_0532_123_45_67.txt", b"x");
        let server = MockServer::start().await;
        let turn = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .respond_with(
                move |_: &Request| match turn.fetch_add(1, Ordering::SeqCst) {
                    0 => tool_call("c0", "list_files", json!({})),
                    1 => tool_call("c1", "read_file", json!({"path": "veri.json"})),
                    2 => tool_call("c2", "read_file", json!({"path": "uzun.txt"})),
                    3 => tool_call("c3", "read_file", json!({"path": "yok/10000000146.txt"})),
                    _ => stream(&[json!({"content": "Tamam."})], "stop"),
                },
            )
            .mount(&server)
            .await;
        let mut agent = Agent::new(
            MaskedModel::new(evren(&server), true),
            Always(UserDecision::Approved),
            registry(&sandbox),
        );
        agent
            .run(
                "１０００００００１４６ ve 100\u{a0}000\u{200b}001\u{a0}46, 0532\u{a0}123\u{a0}45\u{a0}67",
                &mut |_: AgentEvent<'_>| {},
            )
            .await
            .unwrap();

        let sent = bodies(&server).await;
        assert_eq!(sent.len(), 5);
        for body in &sent {
            let text = readable(&body.to_string());
            for secret in ["1000000014", "000000014", "5321234567", "example.com"] {
                assert!(
                    !text.contains(secret),
                    "{secret} in {:?}",
                    text.find(secret)
                        .map(|at| text.get(at.saturating_sub(60)..at + 60))
                );
            }
        }
    }

    /// Keeps the history key in memory instead of the credential store.
    #[derive(Default)]
    struct MemoryVault(Mutex<Option<[u8; 32]>>);

    impl KeyVault for MemoryVault {
        fn load(&self, _: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
            Ok(lock(&self.0).map(HistoryKey::from_bytes))
        }

        fn save(&self, _: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
            *lock(&self.0) = Some(*key.expose_bytes());
            Ok(())
        }

        fn delete(&self, _: &str) -> Result<(), KeyStoreError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn retries_and_a_reload_from_disk_send_the_same_bytes() {
        let sandbox = Sandbox::new();
        sandbox.write("liste.txt", format!("{TCKN};{IBAN};{EMAIL}\n").as_bytes());
        let server = MockServer::start().await;
        let turn = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .respond_with(
                move |_: &Request| match turn.fetch_add(1, Ordering::SeqCst) {
                    0 => ResponseTemplate::new(429).insert_header("retry-after", "0"),
                    1 => tool_call("c1", "read_file", json!({"path": "liste.txt"})),
                    _ => stream(&[json!({"content": "Tamam."})], "stop"),
                },
            )
            .mount(&server)
            .await;
        let agent = || {
            Agent::new(
                MaskedModel::new(evren(&server), true),
                Always(UserDecision::Approved),
                registry(&sandbox),
            )
        };
        let mut quiet = |_: AgentEvent<'_>| {};

        let mut live = agent();
        live.run(&format!("{PHONE} için listeyi oku"), &mut quiet)
            .await
            .unwrap();

        let dir = sandbox.path("gecmis");
        let store = HistoryStore::open(&dir, MemoryVault::default()).unwrap();
        let id = SessionId::new("s1").unwrap();
        store.save(&id, live.history()).unwrap();
        let mut loaded = agent();
        loaded.restore(store.load(&id).unwrap());

        for agent in [&mut live, &mut loaded] {
            agent.run("devam", &mut quiet).await.unwrap();
        }
        // The same process, after another conversation.
        let history = loaded.history()[..loaded.history().len() - 2].to_vec();
        loaded.model().reset();
        loaded.restore(Vec::new());
        loaded.run("ali@example.org", &mut quiet).await.unwrap();
        loaded.model().reset();
        loaded.restore(history);
        loaded.run("devam", &mut quiet).await.unwrap();

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 7);
        assert_eq!(requests[0].body, requests[1].body);
        assert!(requests[3].body == requests[4].body);
        assert!(requests[3].body == requests[6].body);
        for request in &requests {
            let text = String::from_utf8_lossy(&request.body);
            assert_clean(&text);
        }
    }

    #[tokio::test]
    async fn a_placeholder_from_a_file_is_copied_as_text() {
        let sandbox = Sandbox::new();
        sandbox.write("sablon.txt", b"Sayin [[TCKN_1]] ve {{AD}}");
        let model = FakeModel::new([
            calls("read_file", json!({"path": "sablon.txt"})),
            calls(
                "write_file",
                json!({"path": "a.txt", "content": "Sayin [[TCKN_1]] ve {{AD}}"}),
            ),
            says("Tamam."),
        ]);
        let mut agent = Agent::new(
            MaskedModel::new(model, true),
            Always(UserDecision::Approved),
            registry(&sandbox),
        );
        agent
            .run(&format!("{TCKN} şablonu kopyala"), &mut |_: AgentEvent<
                '_,
            >| {})
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(sandbox.path("a.txt")).unwrap(),
            "Sayin [[TCKN_1]] ve {{AD}}"
        );
    }

    #[tokio::test]
    async fn history_arguments_numbers_and_keys_are_masked() {
        let model = MaskedModel::new(FakeModel::new([says("x")]), true);
        let history = [
            Message::system("istem"),
            Message::user("oku"),
            Message::Assistant {
                content: Some(format!("{TCKN} için bakıyorum")),
                tool_calls: vec![ToolCall {
                    id: "c".to_owned(),
                    name: "read_file".to_owned(),
                    arguments: json!({
                        "path": format!("{PHONE}.txt"),
                        "no": [10_000_000_146_u64, 5],
                        EMAIL: true,
                    }),
                }],
            },
            Message::tool_result("c", format!("Hata: {IBAN} bulunamadı")),
        ];
        model
            .complete(&history, b"[]", &mut |_: Delta<'_>| {})
            .await
            .unwrap();
        let seen = model.inner().seen.lock().unwrap();
        let sent = serde_json::to_string(&seen[0].0).unwrap();
        assert_clean(&sent);
        assert!(sent.contains("[5]") || sent.contains(",5]"), "{sent}");
    }

    #[tokio::test]
    async fn listed_words_never_leave_and_come_back_real() {
        let sandbox = Sandbox::new();
        sandbox.write("liste.txt", "ZEYNEP KAYA;85\nZeynepe not\n".as_bytes());
        let server = MockServer::start().await;
        let turn = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .respond_with(move |request: &Request| {
                let body = String::from_utf8_lossy(&request.body);
                match turn.fetch_add(1, Ordering::SeqCst) {
                    0 => tool_call("c0", "read_file", json!({"path": "liste.txt"})),
                    1 => {
                        // The first code is the one for the name in the question.
                        let content = format!("{}'ye tebrik", placeholder(&body, "GIZLI"));
                        tool_call(
                            "c1",
                            "write_file",
                            json!({"path": "a.txt", "content": content}),
                        )
                    }
                    _ => stream(&[json!({"content": "Tamam."})], "stop"),
                }
            })
            .mount(&server)
            .await;
        let mut agent = Agent::new(
            MaskedModel::new(evren(&server), true),
            Always(UserDecision::Approved),
            registry(&sandbox),
        );
        assert_eq!(agent.model().hide_status(), HideStatus::Empty);
        agent.model().hide("Zeynep").unwrap();
        agent.model().hide("Kaya").unwrap();
        assert_eq!(agent.model().hide_status(), HideStatus::Hiding(2));
        let mut quiet = |_: AgentEvent<'_>| {};
        agent.run("Zeynep için yaz", &mut quiet).await.unwrap();
        assert_eq!(
            fs::read_to_string(sandbox.path("a.txt")).unwrap(),
            "Zeynep'ye tebrik"
        );
        // A new chat keeps the list.
        agent.model().reset();
        agent.restore(Vec::new());
        agent.run("KAYA kim", &mut quiet).await.unwrap();

        let sent = bodies(&server).await;
        assert_eq!(sent.len(), 4);
        for body in &sent {
            let text = body.to_string().to_lowercase();
            assert!(!text.contains("zeynep") && !text.contains("kaya"), "{text}");
        }
        assert!(format!("{:?}", agent.model().hide("Deniz")).contains("new: true"));
    }

    #[tokio::test]
    async fn list_changes_apply_to_the_whole_history_and_are_otherwise_stable() {
        let model = MaskedModel::new(
            FakeModel::new([says("a"), says("b"), says("c"), says("d")]),
            true,
        );
        let history = [Message::system("istem"), Message::user("Deniz geldi")];
        let ask = async || {
            model
                .complete(&history, b"[]", &mut |_: Delta<'_>| {})
                .await
                .unwrap();
        };
        ask().await;
        model.hide("Deniz").unwrap();
        ask().await;
        ask().await;
        assert!(model.unhide("deniz"));
        ask().await;
        let seen = model.inner().seen.lock().unwrap();
        assert!(seen[0].0[1] == history[1]);
        assert!(seen[1].0[1] != history[1] && seen[1].0 == seen[2].0);
        assert!(seen[3].0[1] == history[1]);
    }

    #[tokio::test]
    async fn switched_off_the_list_hides_nothing_and_says_so() {
        let model = MaskedModel::new(FakeModel::new([says("x")]), false);
        model.hide("Deniz").unwrap();
        assert_eq!(model.hide_status(), HideStatus::Off);
        let request = [Message::user("Deniz")];
        model
            .complete(&request, b"[]", &mut |_: Delta<'_>| {})
            .await
            .unwrap();
        assert!(model.inner().seen.lock().unwrap()[0].0 == request);
        assert_eq!(model.hidden_entries(), ["Deniz"]);
    }

    #[tokio::test]
    async fn switched_off_it_changes_nothing() {
        let model = MaskedModel::new(FakeModel::new([says(TCKN)]), false);
        let request = [Message::system("istem"), Message::user(PHONE)];
        let turn = model
            .complete(&request, b"[]", &mut |_: Delta<'_>| {})
            .await
            .unwrap();
        assert_eq!(turn.text, TCKN);
        assert!(model.inner().seen.lock().unwrap()[0].0 == request);
    }

    #[tokio::test]
    async fn the_limit_holds_for_what_is_really_sent() {
        // Short addresses grow when masked.
        let many: String = (0..100).map(|n| format!("a{n}@b.co ")).collect();
        let request = [Message::system("istem"), Message::user(many.clone())];
        let limit = NOTE.len() + many.len() + 200;
        let model = MaskedModel::new(FakeModel::new([says("x")]), true).with_context_bytes(limit);
        let result = model
            .complete(&request, b"[]", &mut |_: Delta<'_>| {})
            .await;
        assert_eq!(result.map(drop), Err(ModelError(TOO_LARGE)));
        assert!(model.inner().seen.lock().unwrap().is_empty());
        assert_eq!(TOO_LARGE, crate::context::ContextTooLarge.to_string());
    }

    /// Run with `cargo test --release -p evren-core masking_speed -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn masking_speed() {
        for (values, entries) in [
            (100_usize, 0),
            (100, 100),
            (1_000, 0),
            (1_000, 100),
            (3_000, 0),
        ] {
            let rows: Vec<String> = (0..values / 3 + 1)
                .map(|n| {
                    let nine = format!("{}", 100_000_000 + n * 7_919);
                    let digit: Vec<i32> = nine.bytes().map(|b| i32::from(b - b'0')).collect();
                    let odd: i32 = digit.iter().step_by(2).sum();
                    let even: i32 = digit.iter().skip(1).step_by(2).sum();
                    let tenth = (odd * 7 - even).rem_euclid(10);
                    let last = (odd + even + tenth) % 10;
                    format!(
                        "{n};{nine}{tenth}{last};0532 {:03} {:02} {:02};ogrenci{n}@okul.example",
                        n / 1000 + 100,
                        n / 10 % 100,
                        n % 10 * 7,
                    )
                })
                .collect();
            let mut history = vec![Message::system("istem"), Message::user("listeyi oku")];
            let mut size = 0;
            let mut row = 0;
            while size < 240_000 {
                let mut content = String::new();
                while content.len() < 8_000 {
                    content.push_str(&rows[row % rows.len()]);
                    content.push('\n');
                    if row >= rows.len() {
                        content.push_str(
                            "Sayı: E-12345678-903.07.01, 25.12.2026 tarihli 1.250,00 TL\n",
                        );
                    }
                    row += 1;
                }
                size += content.len();
                history.push(Message::tool_result("c", content));
            }
            let model = MaskedModel::new(FakeModel::new([says("x")]), true);
            // One entry that is everywhere, and names that are nowhere.
            for n in 0..entries {
                let name = char::from(b'a' + (n % 26) as u8);
                let entry = if n == 0 {
                    "okul".to_owned()
                } else {
                    format!("Ayşe{name}{n} Yılmaz")
                };
                model.hide(&entry).unwrap();
            }
            let start = std::time::Instant::now();
            drop(model.mask_request(&history));
            let first = start.elapsed();
            history.push(Message::user("devam"));
            let start = std::time::Instant::now();
            drop(model.mask_request(&history));
            let later = start.elapsed();
            let count = lock(&model.session)
                .as_ref()
                .map_or(0, Session::value_count);
            println!(
                "{count} values, {entries} entries, {size} bytes: first {first:?}, later {later:?}"
            );
        }
    }
}
