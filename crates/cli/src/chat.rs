//! `evren-ajan chat`: a streamed conversation with the agent in one folder.
//! Everything that protects the user is set up by [`AgentSession`].

mod approval;
mod commands;
mod input;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, anyhow, bail};
use evren_client::{
    client::EvrenClient,
    keystore::KeyStore,
    models::{Model, automatic_model},
};
use evren_core::{
    agent::AgentEvent,
    masked::HiddenWords,
    session::{AgentSession, Keys, SessionConfig, check_folder},
};
use evren_policy::{
    config::{Mode, PolicyConfig},
    settings::UserSettings,
};

use crate::console::{Console, Terminal, printable};
pub(crate) use approval::is_yes;
use approval::{Ask, show_event};
use commands::Outcome;
pub use input::{Input, StdinLines};

const HELP: &str = "\
/geri                 ajanın son dosya değişikliğini geri alır
/yeni                 yeni bir sohbet başlatır
/kaydet               bu sohbeti şifreli olarak bu bilgisayara kaydetmeye başlar
/devam                son kaydedilen sohbeti açar
/sil                  bu bilgisayarda kayıtlı bütün sohbetleri siler
/gizle [sözcük]       adı ya da sözcüğü modele gizler; sözcük yazmazsan listeyi gösterir
/çıkar sözcük         gizleme listesinden çıkarır
/maskeleme [aç|kapat] kişisel bilgilerin gizlenmesini gösterir, açar ya da kapatır
/hafıza [aç|kapat|sil numara|temizle]
                      hafızayı gösterir ve yönetir
/beceriler            hazır iş kalıplarını listeler
/yardım               bu listeyi gösterir
/çık                  programdan çıkar
Yanıt gelirken durdurmak için Ctrl+C.";

pub struct Settings {
    /// The folder the agent may work in.
    pub folder: PathBuf,
    /// Where the program keeps its records.
    pub data_dir: PathBuf,
    /// Read once at start.
    pub policy: PolicyConfig,
    /// Read once at start.
    pub choices: UserSettings,
    pub keys: Keys,
}

/// Lets the user pick among the models that can use tools.
async fn choose_model(
    console: &impl Console,
    input: &impl Input,
    models: &[Model],
) -> anyhow::Result<String> {
    let usable: Vec<&Model> = models.iter().filter(|m| m.supports_tools()).collect();
    let Some(first) = usable.first() else {
        bail!("Bu anahtarla kullanılabilecek, araç destekli bir model görünmüyor.");
    };
    if usable.len() == 1 {
        return Ok(first.id.clone());
    }
    console.say("Modeller:");
    for (index, model) in usable.iter().enumerate() {
        console.say(&format!("  {}. {}", index + 1, printable(&model.id)));
    }
    let default = automatic_model(models)
        .and_then(|id| usable.iter().position(|model| model.id == id))
        .unwrap_or(0);
    console.show(&format!("Numara yaz (Enter: {}): ", default + 1));
    let answer = input.line().await.unwrap_or_default();
    let chosen = answer
        .parse::<usize>()
        .ok()
        .and_then(|number| usable.get(number.checked_sub(1)?))
        .unwrap_or(&usable[default]);
    Ok(chosen.id.clone())
}

pub async fn chat<C, I>(
    console: Arc<C>,
    input: Arc<I>,
    client: EvrenClient,
    settings: Settings,
) -> anyhow::Result<()>
where
    C: Console + 'static,
    I: Input + 'static,
{
    // Before anything is sent.
    if let Some(problem) = settings.policy.admin_error() {
        bail!("{problem}");
    }
    check_folder(&settings.data_dir, &settings.folder)?;
    let models = client
        .list_models()
        .await
        .map_err(|error| anyhow!("{}", error.user_message()))?;
    let model = choose_model(console.as_ref(), input.as_ref(), &models).await?;

    let approver = Ask {
        console: Arc::clone(&console),
        input: Arc::clone(&input),
    };
    // There is no provider yet, so EVREN answers in either mode.
    // This crate's own feature: the policy crate may have it without the program.
    let consent = settings
        .choices
        .open_warning
        .filter(|_| cfg!(feature = "open-providers"));
    let policy = settings.policy.with_user_choice(consent);
    let mode = match policy.mode() {
        Mode::Secure => "Güvenli Mod",
        Mode::Open => "Açık Mod (sağlayıcı eklenmedi, her şey EVREN'e gider)",
    };
    let mut session = AgentSession::start(SessionConfig {
        policy,
        settings: settings.choices,
        data_dir: settings.data_dir,
        folder: settings.folder,
        client: Arc::new(client),
        model,
        approver,
        keys: settings.keys,
        hidden: HiddenWords::default(),
    })
    .await?;

    console.say(&format!(
        "{mode} · model: {} · yardım için /yardım",
        printable(session.model_id())
    ));
    // Only what differs from the protected defaults.
    let masking = session.masking();
    if !masking.enabled || masking.locked {
        console.say(masking.explanation);
    }
    let memory = session.memory();
    if memory.enabled || memory.locked {
        console.say(memory.explanation);
    }
    commands::show_notices(console.as_ref(), &mut session);

    loop {
        console.show("\nSen: ");
        let line = tokio::select! {
            line = input.line() => line,
            _ = tokio::signal::ctrl_c() => None,
        };
        let Some(line) = line else { break };
        if line.is_empty() {
            continue;
        }
        if line.starts_with('/') {
            let outcome =
                commands::run(console.as_ref(), input.as_ref(), &mut session, &line).await;
            commands::show_notices(console.as_ref(), &mut session);
            match outcome {
                Outcome::Quit => break,
                Outcome::Continue => continue,
            }
        }
        let observer_console = Arc::clone(&console);
        let mut observer = |event: AgentEvent<'_>| show_event(observer_console.as_ref(), event);
        let result = tokio::select! {
            result = session.run(&line, &mut observer) => Some(result),
            _ = tokio::signal::ctrl_c() => None,
        };
        match result {
            Some(Ok(())) => console.say(""),
            Some(Err(error)) => console.say(&format!("\n{error}")),
            None => {
                if let Err(error) = session.interrupted() {
                    console.say(&format!("\n[Sohbet kaydedilemedi: {error}]"));
                }
                console.say("\nDurduruldu.");
            }
        }
        if let Some(remaining) = session.remaining_tokens() {
            console.say(&format!("(Bugün kalan kota: {remaining} token)"));
        }
    }
    console.say("Görüşmek üzere.");
    Ok(())
}

/// The folder for the program's records, per user.
pub(crate) fn data_dir() -> anyhow::Result<PathBuf> {
    evren_policy::settings::data_dir().ok_or_else(|| anyhow!("Kullanıcı veri klasörü bulunamadı."))
}

pub fn run_native(folder: Option<&Path>) -> anyhow::Result<()> {
    let data_dir = data_dir()?;
    let policy = PolicyConfig::load(None);
    // A policy that cannot be used stops everything before the key is read.
    if let Some(problem) = policy.admin_error() {
        bail!("{problem}");
    }
    let choices = UserSettings::load(&data_dir);
    let Some(key) = KeyStore::native()?.load()? else {
        bail!("Önce giriş yapmalısın: evren-ajan login");
    };
    let client = EvrenClient::new(key).map_err(|error| anyhow!("{}", error.user_message()))?;
    let folder = match folder {
        Some(folder) => folder.to_owned(),
        None => {
            let answer = Terminal
                .ask("Ajanın çalışacağı klasörün yolunu yaz: ")
                .filter(|answer| !answer.is_empty())
                .ok_or_else(|| anyhow!("Klasör seçilmedi."))?;
            PathBuf::from(answer.trim_matches('"'))
        }
    };
    let settings = Settings {
        folder,
        data_dir,
        policy,
        choices,
        keys: Keys::Native,
    };
    let runtime = tokio::runtime::Runtime::new().context("Program başlatılamadı.")?;
    let result = runtime.block_on(async {
        chat(
            Arc::new(Terminal),
            Arc::new(StdinLines::start()),
            client,
            settings,
        )
        .await
    });
    // The input thread may still be blocked on a read.
    runtime.shutdown_timeout(Duration::from_secs(1));
    result
}

#[cfg(test)]
mod e2e;
#[cfg(test)]
pub(super) mod tests;
