//! The chat history, with made-up words and temporary folders.

use super::*;

fn settings(history: bool) -> UserSettings {
    UserSettings {
        history: Some(history),
        ..UserSettings::default()
    }
}

/// A new program run: a new hide list, nothing in memory.
async fn run_of(folders: &Folders, server: &MockServer) -> AgentSession<Refuse> {
    let policy = PolicyConfig::for_tests(None, false);
    let mut config = folders.config(server, policy);
    config.settings = settings(true);
    AgentSession::start(config).await.unwrap()
}

fn files(folders: &Folders) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folders.0.join("data").join(HISTORY_DIR))
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.ends_with(".evh") || name.ends_with(".evs"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn listed(folders: &Folders) -> ChatList {
    let keys = Keys::Vault(Arc::clone(&folders.1) as Arc<dyn KeyVault>);
    list_chats(&folders.0.join("data"), &keys).unwrap()
}

#[tokio::test]
async fn every_conversation_is_saved_from_its_first_message_and_none_empty() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = run_of(&folders, &server).await;
    session.new_chat().await.unwrap();
    assert!(files(&folders).is_empty() && session.current_chat().is_none());

    say(&mut session, "bir").await;
    assert_eq!(files(&folders).len(), 2);
    session.new_chat().await.unwrap();
    say(&mut session, "iki").await;
    assert_eq!(files(&folders).len(), 4);
    assert_eq!(listed(&folders).chats.len(), 2);
}

#[tokio::test]
async fn switching_on_saves_the_conversation_and_off_deletes_nothing() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    say(&mut session, "once konusulan").await;
    assert!(files(&folders).is_empty());

    session.apply_settings(settings(true)).await.unwrap();
    assert_eq!(files(&folders).len(), 2);
    assert_eq!(listed(&folders).chats[0].title, "once konusulan");

    session.apply_settings(settings(false)).await.unwrap();
    assert!(session.current_chat().is_none() && !session.is_saving());
    session.new_chat().await.unwrap();
    say(&mut session, "sonra").await;
    assert_eq!(files(&folders).len(), 2);
}

#[tokio::test]
async fn a_reopened_conversation_in_a_new_run_still_hides_the_names() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut first = run_of(&folders, &server).await;
    first.hide("Zerrin").unwrap();
    say(&mut first, "Zerrin hakkında yazı").await;
    let id = first.current_chat().unwrap().clone();
    // A name added afterwards is kept without another message.
    first.hide("Sumbul").unwrap();
    first.keep_hidden_names();
    drop(first);
    for name in files(&folders) {
        let bytes = fs::read(folders.0.join("data").join(HISTORY_DIR).join(name)).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("Zerrin") && !text.contains("Sumbul"));
    }

    let mut second = run_of(&folders, &server).await;
    assert!(second.hidden_entries().is_empty());
    let opened = second.open_chat(&id).await.unwrap();
    assert_eq!(
        opened,
        Opened {
            count: 2,
            other_folder: None,
            old_format: false
        }
    );
    assert_eq!(second.hidden_entries(), ["Zerrin", "Sumbul"]);
    say(&mut second, "Sumbul Hanım'a da").await;
    let last = bodies(&server).await.pop().unwrap();
    assert!(
        !last.contains("Zerrin") && !last.contains("Sumbul"),
        "{last}"
    );
    assert!(last.contains("GIZLI"));
    assert_eq!(second.current_chat(), Some(&id));
    assert_eq!(second.history().len(), 4);
}

/// Saves a conversation the way versions before the hidden names did.
fn keep_old(folders: &Folders, id: &SessionId, text: &str) -> PathBuf {
    let dir = folders.0.join("data").join(HISTORY_DIR);
    let store = HistoryStore::open(&dir, Shared(folders.1.clone())).unwrap();
    store.save(id, &[Message::user(text)]).unwrap();
    dir.join(format!("session-{}.evh", id.as_str()))
}

#[tokio::test]
async fn an_old_conversation_keeps_its_reminder_until_a_name_is_added() {
    let (folders, server) = (Folders::new(), gateway().await);
    let id = SessionId::new("eski").unwrap();
    let file = keep_old(&folders, &id, "Zerrin icin yazi");
    let before = fs::read(&file).unwrap();

    let mut session = run_of(&folders, &server).await;
    // A word left over from another chat is not this chat's names.
    session.hide("Mehmet").unwrap();
    assert!(session.open_chat(&id).await.unwrap().old_format);
    session.keep_hidden_names();
    session.new_chat().await.unwrap();
    assert_eq!(fs::read(&file).unwrap(), before);

    assert!(session.open_chat(&id).await.unwrap().old_format);
    say(&mut session, "devam").await;
    session.new_chat().await.unwrap();
    assert!(session.open_chat(&id).await.unwrap().old_format);

    session.hide("Zerrin").unwrap();
    session.new_chat().await.unwrap();
    let mut next = run_of(&folders, &server).await;
    assert!(!next.open_chat(&id).await.unwrap().old_format);
    assert_eq!(next.hidden_entries(), ["Mehmet", "Zerrin"]);
}

#[tokio::test]
async fn a_masked_conversation_stays_masked_when_opened_with_masking_off() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut first = run_of(&folders, &server).await;
    say(&mut first, &format!("Kimlik no {TCKN}")).await;
    let masked = first.current_chat().unwrap().clone();
    let old = SessionId::new("eski").unwrap();
    keep_old(&folders, &old, "eski");

    let mut config = folders.config(&server, PolicyConfig::for_tests(None, false));
    config.settings = settings(true);
    config.settings.masking = Some(false);
    let mut session = AgentSession::start(config).await.unwrap();
    say(&mut session, &format!("Kimlik no {TCKN}")).await;
    let plain = session.current_chat().unwrap().clone();

    session.open_chat(&masked).await.unwrap();
    assert!(session.masking_active());
    say(&mut session, "devam").await;
    let last = bodies(&server).await.pop().unwrap();
    assert!(!last.contains(TCKN), "{last}");

    session.new_chat().await.unwrap();
    assert!(!session.masking_active());
    session.open_chat(&plain).await.unwrap();
    assert!(!session.masking_active());
    session.open_chat(&old).await.unwrap();
    assert!(session.masking_active());
    // Still marked after being written again.
    session.new_chat().await.unwrap();
    session.open_chat(&masked).await.unwrap();
    assert!(session.masking_active());
}

#[tokio::test]
async fn nothing_opens_when_the_names_do_not_fit_the_list() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut first = run_of(&folders, &server).await;
    first.hide("Zerrin").unwrap();
    say(&mut first, "Zerrin").await;
    let id = first.current_chat().unwrap().clone();

    let mut second = run_of(&folders, &server).await;
    for index in 0..200 {
        second.hide(&format!("Sozcuk{index}")).unwrap();
    }
    assert!(matches!(
        second.open_chat(&id).await,
        Err(SessionError::HiddenNames)
    ));
    assert!(second.history().is_empty() && second.current_chat().is_none());
}

#[tokio::test]
async fn the_folder_of_another_conversation_is_named_and_not_taken() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut first = run_of(&folders, &server).await;
    say(&mut first, "merhaba").await;
    let id = first.current_chat().unwrap().clone();

    let other = folders.0.join("baska");
    fs::create_dir_all(&other).unwrap();
    let mut config = folders.config(&server, PolicyConfig::for_tests(None, false));
    config.folder = other;
    let mut second = AgentSession::start(config).await.unwrap();
    let opened = second.open_chat(&id).await.unwrap();
    assert_eq!(opened.other_folder.as_deref(), Some("ws"));
    say(&mut second, "devam").await;
    assert_eq!(listed(&folders).chats[0].folder.as_deref(), Some("ws"));
}

#[tokio::test]
async fn deleting_never_lets_a_conversation_come_back() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = run_of(&folders, &server).await;
    say(&mut session, "birinci").await;
    let first = session.current_chat().unwrap().clone();
    session.new_chat().await.unwrap();
    say(&mut session, "ikinci").await;

    assert!(!session.delete_chat(&first).await.unwrap());
    assert!(matches!(
        session.delete_chat(&first).await,
        Err(SessionError::NoSavedChat)
    ));
    assert_eq!(session.history().len(), 2);
    let second = session.current_chat().unwrap().clone();
    assert!(session.delete_chat(&second).await.unwrap());
    assert!(session.history().is_empty() && files(&folders).is_empty());

    say(&mut session, "ucuncu").await;
    session.delete_saved_chats().unwrap().confirm().unwrap();
    say(&mut session, "devam").await;
    assert!(files(&folders).is_empty());
    session.new_chat().await.unwrap();
    say(&mut session, "dorduncu").await;
    assert_eq!(files(&folders).len(), 2);
}

#[tokio::test]
async fn a_second_window_neither_overwrites_nor_brings_back() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut one = run_of(&folders, &server).await;
    say(&mut one, "ortak").await;
    let id = one.current_chat().unwrap().clone();
    let mut two = run_of(&folders, &server).await;
    two.open_chat(&id).await.unwrap();

    say(&mut one, "birinci pencere").await;
    say(&mut two, "ikinci pencere").await;
    let other = two.current_chat().unwrap().clone();
    assert_ne!(other, id);
    assert_eq!(two.take_notices(), [SAVED_APART]);
    assert_eq!(listed(&folders).chats.len(), 2);

    two.delete_chat(&id).await.unwrap();
    let mut gone = false;
    one.run("yine", &mut |event: AgentEvent<'_>| {
        gone |= matches!(event, AgentEvent::SaveFailed(HistoryError::Gone));
    })
    .await
    .unwrap();
    assert!(gone && one.current_chat().is_none());
    say(&mut one, "bir daha").await;
    let left = listed(&folders);
    assert_eq!(left.chats.len(), 1);
    assert_eq!(left.chats[0].id, other);
}

#[tokio::test]
async fn a_failed_first_message_is_kept() {
    let folders = Folders::new();
    let server = MockServer::start().await;
    let mut session = run_of(&folders, &server).await;
    let failed = session
        .run("cevapsız soru", &mut |_: AgentEvent<'_>| {})
        .await;
    assert!(failed.is_err());
    assert_eq!(listed(&folders).chats[0].title, "cevapsız soru");
}

#[tokio::test]
async fn a_forbidden_history_saves_and_opens_nothing_but_still_deletes() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut before = run_of(&folders, &server).await;
    say(&mut before, "eski").await;
    let id = before.current_chat().unwrap().clone();

    let mut config = folders.config(&server, PolicyConfig::history_off_for_tests());
    config.settings = settings(true);
    let mut session = AgentSession::start(config).await.unwrap();
    say(&mut session, "yeni").await;
    assert_eq!(files(&folders).len(), 2);
    assert!(matches!(
        session.start_saving(),
        Err(SessionError::Locked(_))
    ));
    assert!(matches!(
        session.resume_latest().await,
        Err(SessionError::Locked(_))
    ));
    assert!(matches!(
        session.open_chat(&id).await,
        Err(SessionError::Locked(_))
    ));
    session.delete_chat(&id).await.unwrap();
    assert!(files(&folders).is_empty());
}
