use std::fs;

use evren_policy::config::PolicyConfig;
use wiremock::MockServer;

use super::super::tests::{app, json_of};
use super::*;

fn form(address: &str, key: Option<&str>, host: &str) -> ProviderForm {
    ProviderForm {
        kind: "openai".to_owned(),
        address: address.to_owned(),
        key: key.map(|key| Zeroizing::new(key.to_owned())),
        host: host.to_owned(),
    }
}

const ADDRESS: &str = "https://provider.example/v1";
const HOST: &str = "provider.example";

#[cfg(not(feature = "open-providers"))]
#[tokio::test]
async fn a_public_build_refuses_every_provider_command() {
    let server = MockServer::start().await;
    let mut app = app(&server);
    app.bridge.policy = PolicyConfig::permitting_open_for_tests(false);
    fs::create_dir_all(&app.folder.0).unwrap();
    // Whatever an open build left behind.
    fs::write(
        app.folder.0.join("provider.toml"),
        format!("kind = \"openai\"\naddress = \"{ADDRESS}\"\nmodel = \"m\"\n"),
    )
    .unwrap();
    let key = Some("sk-made-up");
    let refusals = [
        app.bridge.provider_get().await.map(drop),
        app.bridge.provider_preview(ADDRESS).map(drop),
        app.bridge
            .provider_test(form(ADDRESS, key, HOST))
            .await
            .map(drop),
        app.bridge
            .provider_save(form(ADDRESS, key, HOST), "m".to_owned())
            .await,
        app.bridge.provider_delete().await,
    ];
    for refused in refusals {
        assert_eq!(refused.unwrap_err().code, "refused");
    }
    let status = json_of(app.bridge.status().await.unwrap());
    assert_eq!(status["openMode"]["provider"], false);
    assert_eq!(app.folder.audit(), "");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[cfg(feature = "open-providers")]
mod open_build {
    use std::sync::Arc;

    use evren_policy::config::{Mode, OPEN_WARNING_VERSION};
    use evren_policy::http::open::{OpenHttpClient, ProviderAddress};
    use evren_providers::strings;
    use serde_json::{Value, json};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};

    use super::super::super::lock;
    use super::super::super::tests::{App, FakeProviderKeys, Folder};
    use super::super::super::{CommandError, Sink};
    use super::*;

    const KEY: &str = "sk-made-up-provider-key";
    /// A made-up identity number whose check digits are right.
    const TCKN: &str = "10000000146";

    struct Open {
        app: App,
        evren: MockServer,
        provider: MockServer,
        keys: Arc<FakeProviderKeys>,
        /// Every address a client was built for.
        asked: Arc<std::sync::Mutex<Vec<String>>>,
        _work: Folder,
    }

    fn stream(body: String) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
    }

    fn openai_answer(text: &str) -> ResponseTemplate {
        let chunk = json!({"choices": [{"index": 0, "delta": {"content": text},
            "finish_reason": "stop"}]});
        stream(format!("data: {chunk}\n\ndata: [DONE]\n\n"))
    }

    fn anthropic_answer(text: &str) -> ResponseTemplate {
        let events = [
            json!({"type": "message_start"}),
            json!({"type": "content_block_start", "index": 0,
                "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "text_delta", "text": text}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
            json!({"type": "message_stop"}),
        ];
        stream(
            events
                .iter()
                .map(|event| format!("data: {event}\n\n"))
                .collect(),
        )
    }

    async fn serve(server: &MockServer, verb: &str, route: &str, answer: ResponseTemplate) {
        Mock::given(method(verb))
            .and(path(route))
            .respond_with(answer)
            .mount(server)
            .await;
    }

    async fn models(server: &MockServer, id: &str) {
        let body = json!({"data": [{"id": id, "capabilities": {"tools": true}}]});
        let answer = ResponseTemplate::new(200).set_body_json(body);
        serve(server, "GET", "/v1/models", answer).await;
    }

    /// An app in Secure Mode on a machine that permits Open Mode.
    async fn setup() -> Open {
        let (evren, provider) = (MockServer::start().await, MockServer::start().await);
        models(&evren, "m").await;
        serve(
            &evren,
            "POST",
            "/v1/chat/completions",
            openai_answer("EVREN'den"),
        )
        .await;
        let mut app = app(&evren);
        app.bridge.policy = PolicyConfig::permitting_open_for_tests(false);
        let keys = Arc::new(FakeProviderKeys::default());
        app.bridge.host.provider_keys = Arc::clone(&keys) as _;
        let asked = Arc::<std::sync::Mutex<Vec<String>>>::default();
        let (record, url) = (Arc::clone(&asked), format!("{}/v1", provider.uri()));
        app.bridge.host.open_connect = Arc::new(move |proof, address: ProviderAddress| {
            lock(&record).push(address.as_str().to_owned());
            OpenHttpClient::for_loopback(proof, &url)
        });
        let work = Folder::new();
        fs::create_dir_all(&work.0).unwrap();
        app.bridge.folder_set(work.0.clone()).await.unwrap();
        Open {
            app,
            evren,
            provider,
            keys,
            asked,
            _work: work,
        }
    }

    impl Open {
        async fn on(&self) {
            self.app
                .bridge
                .open_mode_on(u64::from(OPEN_WARNING_VERSION))
                .await
                .unwrap();
        }

        async fn add(&self) {
            self.app
                .bridge
                .provider_save(form(ADDRESS, Some(KEY), HOST), "m1".to_owned())
                .await
                .unwrap();
        }

        async fn send(&self, text: &str) -> (Result<(), CommandError>, Vec<Value>) {
            let events = Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = Arc::clone(&events);
            let sink: Sink = Arc::new(move |event| {
                lock(&seen).push(serde_json::to_value(event).unwrap());
                true
            });
            let result = self
                .app
                .bridge
                .chat_send(Zeroizing::new(text.to_owned()), sink)
                .await;
            let events = lock(&events).clone();
            (result.map(drop), events)
        }

        async fn has_provider(&self) -> bool {
            let status = json_of(self.app.bridge.status().await.unwrap());
            status["openMode"]["provider"] == true
        }
    }

    fn said(events: &[Value], kind: &str) -> String {
        events
            .iter()
            .filter(|event| event["type"] == kind)
            .filter_map(|event| event["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The requests for an answer that reached `server`.
    async fn asked_for_answers(server: &MockServer) -> Vec<wiremock::Request> {
        let requests = server.received_requests().await.unwrap();
        requests
            .into_iter()
            .filter(|request| request.method.as_str() == "POST")
            .collect()
    }

    #[tokio::test]
    async fn add_test_converse_and_go_back() {
        let open = setup().await;
        let bridge = &open.app.bridge;
        models(&open.provider, "m1").await;
        serve(
            &open.provider,
            "POST",
            "/v1/chat/completions",
            openai_answer("Sağlayıcıdan"),
        )
        .await;

        // Nothing of it works in Secure Mode.
        let early = bridge.provider_test(form(ADDRESS, Some(KEY), HOST)).await;
        assert_eq!(early.unwrap_err().code, "locked");
        let early = bridge
            .provider_save(form(ADDRESS, Some(KEY), HOST), "m1".to_owned())
            .await;
        assert_eq!(early.unwrap_err().code, "locked");
        assert_eq!(bridge.policy_now().mode(), Mode::Secure);

        open.on().await;
        assert!(!open.has_provider().await);
        let (result, events) = open.send("ilkozelsoz").await;
        result.unwrap();
        assert!(said(&events, "notice").contains(strings::ANSWERED_BY_EVREN));
        assert_eq!(said(&events, "text"), "EVREN'den");

        let unseen = bridge
            .provider_test(form(ADDRESS, Some(KEY), "other.example"))
            .await;
        assert_eq!(unseen.unwrap_err().message, strings::HOST_UNCONFIRMED);
        assert!(open.provider.received_requests().await.unwrap().is_empty());

        let found = bridge.provider_test(form(ADDRESS, Some(KEY), HOST)).await;
        assert_eq!(found.unwrap(), ["m1"]);
        let tests = open.provider.received_requests().await.unwrap();
        assert!(tests[0].body.is_empty());
        assert_eq!(
            tests[0].headers["authorization"].to_str().unwrap(),
            format!("Bearer {KEY}")
        );

        open.add().await;
        assert!(open.has_provider().await);
        let info = json_of(bridge.provider_get().await.unwrap());
        assert_eq!(info["host"], HOST);
        assert_eq!(info["hasKey"], true);
        assert!(!info.to_string().contains(KEY));
        let file = fs::read_to_string(open.app.folder.0.join("provider.toml")).unwrap();
        assert!(!file.contains(KEY));

        let evren_before = asked_for_answers(&open.evren).await.len();
        let (result, events) = open.send(&format!("numaram {TCKN}")).await;
        result.unwrap();
        assert_eq!(said(&events, "text"), "Sağlayıcıdan");
        let notices = said(&events, "notice");
        assert!(notices.contains(strings::ANSWERED_BY) && notices.contains(HOST));
        assert!(notices.contains(strings::EVREN_ONLY));
        let sent = asked_for_answers(&open.provider).await;
        assert_eq!(sent.len(), 1);
        let body = String::from_utf8_lossy(&sent[0].body);
        assert!(!body.contains(TCKN) && body.contains("[[TCKN_"), "{body}");
        for absent in [
            "ilkozelsoz",
            "EVREN'den",
            "\"ocr\"",
            "screen_",
            "evren_llm_",
        ] {
            assert!(!body.contains(absent), "{absent}");
        }
        assert!(!format!("{:?}", sent[0].headers).contains("evren_llm_"));
        assert_eq!(asked_for_answers(&open.evren).await.len(), evren_before);
        assert_eq!(bridge.quota().await.unwrap().remaining_tokens, None);
        // Not saved with the history on either, and none is opened to it.
        bridge.settings_set(None, None, Some(true)).await.unwrap();
        let opened = bridge.chat_open("abc".into()).await.err().unwrap();
        assert_eq!(opened.message, strings::NOT_SAVED_HERE);
        let listed = bridge.chat_list().await.unwrap();
        assert!(listed.chats.is_empty() && listed.current.is_none());

        assert_eq!(bridge.open_mode_off().await.unwrap(), None);
        assert!(!open.has_provider().await);
        let (result, events) = open.send("sonra").await;
        result.unwrap();
        assert_eq!(said(&events, "text"), "EVREN'den");
        assert_eq!(asked_for_answers(&open.provider).await.len(), 1);
        let to_evren = asked_for_answers(&open.evren).await;
        let last = String::from_utf8_lossy(&to_evren.last().unwrap().body);
        assert!(!last.contains("numaram"), "{last}");

        // The key stays until the provider is deleted, in either mode.
        assert!(lock(&open.keys.0).is_some());
        bridge.provider_delete().await.unwrap();
        assert!(lock(&open.keys.0).is_none());
        assert!(bridge.provider_get().await.unwrap().is_none());

        let audit = open.app.folder.audit();
        for tool in [
            "provider_test",
            "provider_save",
            "provider_use",
            "provider_delete",
        ] {
            assert!(audit.contains(tool), "{tool}");
        }
        for secret in [KEY, HOST, "m1\"", TCKN] {
            assert!(!audit.contains(secret), "{secret}");
        }
    }

    #[tokio::test]
    async fn a_wrong_key_is_shown_and_evren_does_not_answer_instead() {
        let open = setup().await;
        for (verb, route) in [("GET", "/v1/models"), ("POST", "/v1/chat/completions")] {
            serve(&open.provider, verb, route, ResponseTemplate::new(401)).await;
        }
        open.on().await;
        let tested = open
            .app
            .bridge
            .provider_test(form(ADDRESS, Some(KEY), HOST))
            .await;
        assert_eq!(tested.unwrap_err().message, strings::BAD_KEY);
        open.add().await;
        let (result, _) = open.send("merhaba").await;
        let error = result.unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            ("refused", strings::BAD_KEY)
        );
        assert!(asked_for_answers(&open.evren).await.is_empty());
    }

    #[tokio::test]
    async fn an_anthropic_compatible_provider_answers_too() {
        let open = setup().await;
        let answer = anthropic_answer("Mesajlardan");
        serve(&open.provider, "POST", "/v1/messages", answer).await;
        models(&open.provider, "m2").await;
        open.on().await;
        let mut typed = form(ADDRESS, Some(KEY), HOST);
        typed.kind = "anthropic".to_owned();
        assert_eq!(open.app.bridge.provider_test(typed).await.unwrap(), ["m2"]);
        let mut typed = form(ADDRESS, None, HOST);
        typed.kind = "anthropic".to_owned();
        // A test saves no key.
        let unsaved = open.app.bridge.provider_save(typed, "m2".to_owned()).await;
        assert_eq!(unsaved.unwrap_err().message, strings::KEY_NEEDED);
        let mut typed = form(ADDRESS, Some(KEY), HOST);
        typed.kind = "anthropic".to_owned();
        open.app
            .bridge
            .provider_save(typed, "typed-model".to_owned())
            .await
            .unwrap();
        let (result, events) = open.send("merhaba").await;
        result.unwrap();
        assert_eq!(said(&events, "text"), "Mesajlardan");
        let sent = asked_for_answers(&open.provider).await;
        assert_eq!(sent[0].headers["x-api-key"].to_str().unwrap(), KEY);
        assert!(String::from_utf8_lossy(&sent[0].body).contains("typed-model"));
    }

    #[tokio::test]
    async fn another_address_needs_the_key_again() {
        let open = setup().await;
        let bridge = &open.app.bridge;
        open.on().await;
        open.add().await;
        let other = "https://other.example/v1";
        for key in [None, Some(""), Some("  ")] {
            let saved = bridge
                .provider_save(form(other, key, "other.example"), "m1".to_owned())
                .await;
            assert_eq!(saved.unwrap_err().message, strings::KEY_NEEDED);
            let tested = bridge
                .provider_test(form(other, key, "other.example"))
                .await;
            assert_eq!(tested.unwrap_err().message, strings::KEY_NEEDED);
        }
        // Same server, another path: still another address.
        let longer = bridge
            .provider_test(form("https://provider.example/v2", None, HOST))
            .await;
        assert_eq!(longer.unwrap_err().message, strings::KEY_NEEDED);
        assert!(lock(&open.asked).iter().all(|address| address == ADDRESS));
        assert!(open.provider.received_requests().await.unwrap().is_empty());
        // The very address keeps its key, however it is typed.
        bridge
            .provider_save(
                form("https://PROVIDER.example/v1/", None, HOST),
                "m2".to_owned(),
            )
            .await
            .unwrap();
        assert_eq!(
            *lock(&open.keys.0),
            Some((ADDRESS.to_owned(), KEY.to_owned()))
        );

        let evren_key = Some("evren_llm_made-up");
        let refused = bridge.provider_test(form(ADDRESS, evren_key, HOST)).await;
        assert_eq!(refused.unwrap_err().message, strings::BAD_KEY);
        for bad in ["http://provider.example", "https://127.0.0.1/v1", "x"] {
            let preview = bridge.provider_preview(bad);
            assert_eq!(preview.unwrap_err().message, strings::BAD_ADDRESS, "{bad}");
        }
        let odd = bridge
            .provider_preview("https://\u{430}pi.provider.example")
            .unwrap();
        assert!(odd.lookalike && odd.host.starts_with("xn--"));
        let model = bridge
            .provider_save(form(ADDRESS, None, HOST), "two words".to_owned())
            .await;
        assert_eq!(model.unwrap_err().message, strings::BAD_MODEL);
    }

    #[tokio::test]
    async fn a_lock_that_appears_ends_the_conversation_before_anything_is_sent() {
        let mut open = setup().await;
        serve(
            &open.provider,
            "POST",
            "/v1/chat/completions",
            openai_answer("Sağlayıcıdan"),
        )
        .await;
        open.on().await;
        open.add().await;
        open.send("bir").await.0.unwrap();

        open.app.bridge.policy = PolicyConfig::permitting_open_for_tests(true);
        assert!(!open.has_provider().await);
        let (result, _) = open.send("iki").await;
        assert_eq!(result.unwrap_err().message, strings::SIDE_CHANGED);
        assert_eq!(asked_for_answers(&open.provider).await.len(), 1);
        assert!(asked_for_answers(&open.evren).await.is_empty());
        let (result, events) = open.send("üç").await;
        result.unwrap();
        assert_eq!(said(&events, "text"), "EVREN'den");
    }

    #[tokio::test]
    async fn a_damaged_file_means_no_provider() {
        let open = setup().await;
        open.on().await;
        open.add().await;
        fs::write(open.app.folder.0.join("provider.toml"), "kind = ").unwrap();
        assert!(!open.has_provider().await);
        assert!(open.app.bridge.provider_get().await.unwrap().is_none());
        let (result, events) = open.send("merhaba").await;
        result.unwrap();
        assert!(said(&events, "notice").contains(strings::ANSWERED_BY_EVREN));
        assert!(open.provider.received_requests().await.unwrap().is_empty());
    }
}
