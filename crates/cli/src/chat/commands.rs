//! The `/` commands of the chat.

use evren_client::keystore::KeyStoreError;
use evren_core::{
    history::HistoryError,
    masked::HideStatus,
    memory::{MemoryRecord, RecordId},
    session::{AgentSession, Applied, SessionError},
    skills::SkillOrigin,
};
use evren_policy::approval::Approver;

use super::{HELP, Input, approval::quoted, is_yes};
use crate::console::{Console, printable};

pub(super) enum Outcome {
    Continue,
    Quit,
}

pub(super) fn show_notices<A: Approver + Sync>(
    console: &impl Console,
    session: &mut AgentSession<A>,
) {
    for notice in session.take_notices() {
        console.say(&printable(&notice));
    }
}

pub(super) async fn run<A: Approver + Sync>(
    console: &impl Console,
    input: &impl Input,
    session: &mut AgentSession<A>,
    line: &str,
) -> Outcome {
    let (command, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(command, rest)| (command, rest.trim()));
    match command {
        "/çık" | "/cik" | "/exit" => return Outcome::Quit,
        "/yardım" | "/yardim" => console.say(HELP),
        "/yeni" => match session.new_chat().await {
            Ok(()) if session.history_switch().enabled && !session.with_provider() => {
                console.say("Yeni sohbet. Sohbet geçmişi açık olduğu için kaydedilir.");
            }
            Ok(()) => console.say("Yeni sohbet. Kaydetmek istersen /kaydet yaz."),
            Err(error) => console.say(&error.to_string()),
        },
        "/geri" => match session.undo() {
            Ok(Some(path)) => console.say(&format!("Geri alındı: {}", printable(&path))),
            Ok(None) => console.say("Geri alınacak bir değişiklik yok."),
            Err(error) => console.say(&error.to_string()),
        },
        "/kaydet" => match session.start_saving() {
            Ok(()) => {
                console.say("Bu sohbet artık şifreli olarak bu bilgisayara kaydediliyor.");
            }
            Err(error) => history_problem(console, &error),
        },
        "/devam" => resume(console, session).await,
        "/sil" => delete_saved(console, input, session).await,
        "/gizle" if rest.is_empty() => show_hidden(console, session),
        "/gizle" => hide(console, input, session, rest).await,
        "/çıkar" | "/cikar" => unhide(console, session, rest),
        "/maskeleme" => masking(console, input, session, rest).await,
        "/hafıza" | "/hafiza" => memory(console, input, session, rest).await,
        "/beceriler" => skills(console, session),
        _ => console.say("Bilinmeyen komut. /yardım yazabilirsin."),
    }
    session.keep_hidden_names();
    show_notices(console, session);
    Outcome::Continue
}

/// Asks a yes or no question, dropping what was typed before it appeared.
async fn confirm(console: &impl Console, input: &impl Input, question: &str) -> bool {
    input.discard_pending();
    console.show(&format!("{question} [e/h]: "));
    input.line().await.is_some_and(|answer| is_yes(&answer))
}

/// For what cannot be taken back: an Enter first, which takes anything half
/// typed, then a clear yes.
async fn confirm_twice(console: &impl Console, input: &impl Input) -> bool {
    input.discard_pending();
    console.show("Onay sorusuna geçmek için Enter'a bas (vazgeçmek için h): ");
    let go_on = input
        .line()
        .await
        .is_some_and(|answer| !matches!(answer.as_str(), "h" | "H"));
    go_on && confirm(console, input, "Emin misin?").await
}

pub(super) fn history_problem(console: &impl Console, error: &SessionError) {
    console.say(&error.to_string());
    if matches!(
        error,
        SessionError::History(
            HistoryError::KeyMissing
                | HistoryError::KeyIdDamaged
                | HistoryError::KeyStore(KeyStoreError::CorruptEntry)
                | HistoryError::AuthenticationFailed
                | HistoryError::Unreadable
        )
    ) {
        console.say("Kayıtlı sohbetleri silip yeniden başlamak için /sil yazabilirsin.");
    }
}

async fn resume<A: Approver + Sync>(console: &impl Console, session: &mut AgentSession<A>) {
    match session.resume_latest().await {
        Ok(opened) => {
            console.say(&format!("{} mesajlık sohbet açıldı.", opened.count));
            if let Some(folder) = &opened.other_folder {
                console.say(&format!(
                    "Bu sohbet başka bir klasörde yapılmıştı: {}. Çalışma klasörü değişmedi.",
                    printable(folder)
                ));
            }
            if !opened.old_format {
                if !session.hidden_entries().is_empty() {
                    console.say(
                        "Gizleme listesi bu sohbetin adlarıyla güncel. Görmek için /gizle yaz.",
                    );
                }
                return;
            }
            let kept = session.hidden_entries().len();
            console.say(&format!(
                "Bu sohbetle gizleme listesi kaydedilmemiş{}. Bu sohbette gizlemek istediğin adlar varsa /gizle ile ekle.",
                if kept == 0 {
                    String::new()
                } else {
                    format!(" (şu an listede {kept} sözcük var)")
                }
            ));
        }
        Err(error) => history_problem(console, &error),
    }
}

async fn delete_saved<A: Approver + Sync>(
    console: &impl Console,
    input: &impl Input,
    session: &mut AgentSession<A>,
) {
    let deletion = match session.delete_saved_chats() {
        Ok(deletion) => deletion,
        Err(error) => return console.say(&error.to_string()),
    };
    console.say("Kayıtlı bütün sohbetler kalıcı olarak silinecek.");
    if !confirm_twice(console, input).await {
        drop(deletion);
        return console.say("Silinmedi.");
    }
    match deletion.confirm() {
        Ok(()) => console.say("Kayıtlı sohbetler silindi."),
        Err(error) => console.say(&error.to_string()),
    }
}

fn show_hidden<A: Approver + Sync>(console: &impl Console, session: &AgentSession<A>) {
    let entries = session.hidden_entries();
    if entries.is_empty() {
        return console.say("Gizleme listesi boş. Eklemek için: /gizle Ad Soyad");
    }
    console.say(
        "Gizlenen sözcükler (liste ayrıca kaydedilmez; saklanan sohbet kendi adlarını hatırlar):",
    );
    for entry in entries {
        console.say(&format!("  {}", printable(&entry)));
    }
    masked_off_warning(console, session);
}

fn masked_off_warning<A: Approver + Sync>(console: &impl Console, session: &AgentSession<A>) {
    if session.hide_status() == HideStatus::Off {
        console.say("Maskeleme kapalı olduğu için liste şu an hiçbir şeyi gizlemiyor. Açmak için: /maskeleme aç");
    }
}

async fn hide<A: Approver + Sync>(
    console: &impl Console,
    input: &impl Input,
    session: &mut AgentSession<A>,
    entry: &str,
) {
    let added = match session.hide(entry) {
        Ok(added) => added,
        Err(error) => return console.say(&error.to_string()),
    };
    console.say(if added.new {
        "Gizleme listesine eklendi."
    } else {
        "Bu zaten listede."
    });
    if !added.not_hidden_alone.is_empty() {
        let words = added.not_hidden_alone.join(", ");
        let question = format!(
            "Bu sözcükler tek başına geçerse gizlenmez: {}. Bunları da ekleyeyim mi?",
            printable(&words)
        );
        if confirm(console, input, &question).await {
            for word in &added.not_hidden_alone {
                if let Err(error) = session.hide(word) {
                    console.say(&error.to_string());
                }
            }
            console.say("Eklendi.");
        }
    }
    masked_off_warning(console, session);
    if added.new && !session.history().is_empty() {
        console.say("Daha önce gönderilenler geri alınamaz; bundan sonraki isteklerde gizlenir.");
    }
}

fn unhide<A: Approver + Sync>(console: &impl Console, session: &AgentSession<A>, entry: &str) {
    if entry.is_empty() {
        console.say("Hangi sözcük çıkarılsın? Örnek: /çıkar Ad Soyad");
    } else if session.unhide(entry) {
        console.say("Listeden çıkarıldı. Bundan sonra bu sözcük modele olduğu gibi gider.");
    } else {
        console.say("Listede böyle bir sözcük yok. Listeyi görmek için: /gizle");
    }
}

async fn masking<A: Approver + Sync>(
    console: &impl Console,
    input: &impl Input,
    session: &mut AgentSession<A>,
    argument: &str,
) {
    match argument {
        "" => {
            console.say(session.masking().explanation);
            if session.masking().enabled != session.masking_active() {
                console.say("Bu sohbette maskeleme hâlâ açık; değişiklik /yeni ile geçerli olur.");
            }
        }
        "aç" | "ac" => match session.set_masking(true).await {
            Ok(_) => console.say("Maskeleme açık. Daha önce gönderilenler geri alınamaz."),
            Err(error) => console.say(&error.to_string()),
        },
        "kapat" => {
            let state = session.masking();
            if state.locked {
                return console.say(state.explanation);
            }
            console.say(
                "Maskelemeyi kapatırsan kimlik numarası, IBAN, telefon, e-posta ve gizlediğin sözcükler EVREN'e olduğu gibi gider.",
            );
            if !confirm(console, input, "Maskeleme kapatılsın mı?").await {
                return console.say("Kapatılmadı.");
            }
            match session.set_masking(false).await {
                Ok(Applied::Now) => console.say("Maskeleme kapatıldı."),
                Ok(Applied::NextChat) => console.say(
                    "Maskeleme kapatıldı; sonraki sohbetten itibaren (/yeni) geçerli. Bu sohbette açık kalıyor.",
                ),
                Err(error) => console.say(&error.to_string()),
            }
        }
        _ => console.say("Kullanım: /maskeleme, /maskeleme aç ya da /maskeleme kapat"),
    }
}

fn record_lines(record: &MemoryRecord) -> String {
    format!(
        "{} · {}{}",
        record.id().as_str(),
        record.section().title(),
        quoted(record.text())
    )
}

async fn memory<A: Approver + Sync>(
    console: &impl Console,
    input: &impl Input,
    session: &mut AgentSession<A>,
    argument: &str,
) {
    let (action, rest) = argument
        .split_once(char::is_whitespace)
        .map_or((argument, ""), |(action, rest)| (action, rest.trim()));
    match (action, rest) {
        ("", _) => {
            console.say(session.memory().explanation);
            match session.memory_records() {
                Ok(records) if records.is_empty() => console.say("Hafızada kayıt yok."),
                Ok(records) => {
                    for record in &records {
                        console.say(&record_lines(record));
                    }
                    console.say("Silmek için: /hafıza sil numara · hepsini silmek için: /hafıza temizle");
                }
                Err(error) => console.say(&error.to_string()),
            }
        }
        ("aç" | "ac", "") => match session.set_memory(true).await {
            Ok(Applied::Now) => console.say("Hafıza açıldı."),
            Ok(Applied::NextChat) => console.say(
                "Hafıza açıldı; sonraki sohbetten itibaren (/yeni) kullanılır.",
            ),
            Err(error) => console.say(&error.to_string()),
        },
        ("kapat", "") => match session.set_memory(false).await {
            Ok(_) => console.say(
                "Hafıza kapatıldı. Ajan artık kayıtları okumaz ve yazmaz; kayıtların silinmedi (/hafıza temizle).",
            ),
            Err(error) => console.say(&error.to_string()),
        },
        ("sil", id) => delete_record(console, input, session, id).await,
        ("temizle", "") => {
            console.say("Bütün hafıza kayıtları kalıcı olarak silinecek.");
            if !confirm_twice(console, input).await {
                return console.say("Silinmedi.");
            }
            match session.clear_memory() {
                Ok(()) => console.say("Hafıza tamamen silindi."),
                Err(error) => console.say(&error.to_string()),
            }
        }
        _ => console.say("Kullanım: /hafıza [aç|kapat|sil numara|temizle]"),
    }
}

async fn delete_record<A: Approver + Sync>(
    console: &impl Console,
    input: &impl Input,
    session: &mut AgentSession<A>,
    id: &str,
) {
    let found = RecordId::new(id)
        .map_err(SessionError::from)
        .and_then(|id| Ok((session.memory_records()?, id)));
    let (records, id) = match found {
        Ok(found) => found,
        Err(error) => return console.say(&error.to_string()),
    };
    let Some(record) = records.iter().find(|record| *record.id() == id) else {
        return console.say("Bu numarayla bir hafıza kaydı bulunamadı.");
    };
    console.say(&record_lines(record));
    if !confirm(console, input, "Bu kayıt silinsin mi?").await {
        return console.say("Silinmedi.");
    }
    match session.delete_memory(&id) {
        Ok(()) => console.say("Kayıt silindi."),
        Err(error) => console.say(&error.to_string()),
    }
}

fn skills<A: Approver + Sync>(console: &impl Console, session: &AgentSession<A>) {
    console.say("Hazır iş kalıpları (ajan isteğine uyanı kendisi yükler):");
    for loaded in session.skills().iter() {
        let origin = if loaded.origin == SkillOrigin::BuiltIn {
            ""
        } else {
            " [kullanıcı]"
        };
        console.say(&format!("  {}{origin}", loaded.skill.name));
    }
    for problem in session.skills().problems() {
        console.say(&format!("Yüklenemedi: {}", printable(&problem.to_string())));
    }
    console.say(&format!(
        "Kendi kalıbını eklemek için: {}",
        printable(&session.user_skills_dir().display().to_string())
    ));
}
