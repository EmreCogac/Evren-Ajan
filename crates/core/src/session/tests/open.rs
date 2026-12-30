use evren_providers::{Answer, Message as Wire, ToolCall, mock::ScriptedModel, strings};

use super::*;

fn listing() -> Answer {
    Answer {
        tool_calls: vec![ToolCall {
            id: "c1".to_owned(),
            name: "list_files".to_owned(),
            arguments: json!({}),
        }],
        ..Answer::default()
    }
}

fn says(text: &str) -> Answer {
    Answer {
        text: text.to_owned(),
        ..Answer::default()
    }
}

fn texts(messages: &[Wire]) -> String {
    messages
        .iter()
        .map(|message| match message {
            Wire::System(content) | Wire::User(content) => content.as_str(),
            Wire::Assistant { content, .. } => content.as_deref().unwrap_or_default(),
            Wire::Tool { content, .. } => content.as_str(),
        })
        .collect()
}

#[tokio::test]
async fn another_model_is_refused_unless_the_mode_is_open() {
    let server = gateway().await;
    for policy in [
        PolicyConfig::for_tests(None, false),
        PolicyConfig::open_for_tests(true),
        PolicyConfig::unusable_for_tests(),
    ] {
        let folders = Folders::new();
        let unusable = policy.admin_error().is_some();
        // An unusable policy does not even start a session.
        let Ok(mut session) = AgentSession::start(folders.config(&server, policy)).await else {
            assert!(unusable);
            continue;
        };
        let model = ScriptedModel::new([says("x")]);
        let seen = model.seen();
        let refused = session.use_provider(Box::new(model)).await;
        assert!(matches!(refused, Err(SessionError::Locked(text)) if text == strings::MODE_CLOSED));
        assert_eq!(session.model_id(), "m");
        say(&mut session, "merhaba").await;
        assert!(seen.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn another_model_sees_only_masked_text_and_gets_no_evren_features() {
    let (folders, server) = (Folders::new(), gateway().await);
    let policy = PolicyConfig::open_for_tests(false);
    let mut session = AgentSession::start(folders.config(&server, policy))
        .await
        .unwrap();
    say(&mut session, "EVREN'e özel söz").await;
    let to_evren = server.received_requests().await.unwrap().len();
    assert!(session.tool_names().contains(&"ocr".to_owned()));

    let model = ScriptedModel::new([listing(), says("Tamam.")]);
    let seen = model.seen();
    session.use_provider(Box::new(model)).await.unwrap();
    assert!(session.history().is_empty());
    assert_eq!(session.model_id(), "mock");
    assert_eq!(session.take_notices(), [strings::EVREN_ONLY]);
    session.set_model("an-evren-model");
    assert_eq!(session.model_id(), "mock");
    // New proxy credentials must not bring the EVREN tool back.
    let client = EvrenClient::for_loopback(
        &format!("{}/v1", server.uri()),
        ApiKey::new("evren_llm_test").unwrap(),
    )
    .unwrap();
    session.set_client(Arc::new(client)).unwrap();
    assert!(!session.tool_names().contains(&"ocr".to_owned()));

    say(&mut session, &format!("kimlik {TCKN}")).await;
    let sent: Vec<String> = seen.lock().unwrap().iter().map(|r| texts(r)).collect();
    assert_eq!(sent.len(), 2);
    for text in &sent {
        assert!(!text.contains(TCKN) && !text.contains("EVREN'e özel söz"));
        assert!(text.contains("[[TCKN_"));
    }
    assert_eq!(session.remaining_tokens(), None);
    assert!(session.take_model_failure().is_none());
    assert_eq!(server.received_requests().await.unwrap().len(), to_evren);
    let audit = fs::read_to_string(folders.0.join("data").join(AUDIT_FILE)).unwrap();
    assert!(audit.contains("list_files"));
    assert!(!audit.contains(TCKN) && !audit.contains("kimlik "));
}

#[tokio::test]
async fn leaving_open_mode_ends_only_a_conversation_with_another_provider() {
    let (folders, server) = (Folders::new(), gateway().await);
    let open = PolicyConfig::open_for_tests(false);
    let mut session = AgentSession::start(folders.config(&server, open.clone()))
        .await
        .unwrap();
    let secure = open.with_user_choice(None);
    assert!(
        session.apply_mode(secure.clone()),
        "an EVREN conversation stays"
    );
    let model = ScriptedModel::new([says("x")]);
    assert!(session.use_provider(Box::new(model)).await.is_err());

    assert!(session.apply_mode(open.clone()));
    let model = ScriptedModel::new([says("x")]);
    session.use_provider(Box::new(model)).await.unwrap();
    assert!(session.apply_mode(open));
    assert!(!session.apply_mode(secure));
}

#[tokio::test]
async fn a_provider_gets_no_screen_tool_no_memory_and_nothing_is_saved() {
    let (folders, server) = (Folders::new(), gateway().await);
    let data = folders.0.join("data");
    UserSettings::update(&data, |settings| {
        settings.memory = Some(true);
        settings.screen = Some(true);
    })
    .unwrap();
    let policy = PolicyConfig::open_for_tests(false);
    let mut session = AgentSession::start(folders.config(&server, policy))
        .await
        .unwrap();
    assert!(has_memory_tools(&session));
    assert_eq!(has_screen_tool(&session), evren_screen::AVAILABLE);
    session.start_saving().unwrap();

    let model = ScriptedModel::new([says("x")]);
    session.use_provider(Box::new(model)).await.unwrap();
    assert!(session.with_provider() && !session.is_saving());
    assert!(
        session
            .take_notices()
            .contains(&strings::NO_MEMORY_HERE.to_owned())
    );
    let bare = |session: &AgentSession<Refuse>| {
        assert!(!has_screen_tool(session));
        assert!(!has_memory_tools(session) && !session.memory_active());
        assert!(!session.tool_names().contains(&"ocr".to_owned()));
    };
    bare(&session);
    // Neither saved switches nor a new conversation bring them back.
    session
        .apply_settings(UserSettings::load(&data))
        .await
        .unwrap();
    bare(&session);
    session.new_chat().await.unwrap();
    bare(&session);

    for refused in [
        session.start_saving(),
        session.resume_latest().await.map(drop),
    ] {
        assert!(
            matches!(refused, Err(SessionError::Locked(text)) if text == strings::NOT_SAVED_HERE)
        );
    }
}
