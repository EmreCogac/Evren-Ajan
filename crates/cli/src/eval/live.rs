//! The live measurement: the only part that talks to EVREN.
//!
//! It starts only when the user runs `evren-ajan eval canli` and confirms the
//! notice. The key comes from the credential store (`KeyStore`), every request
//! goes through `EvrenClient`, which sends it via the policy HTTP client, and
//! the terms of use are never accepted here. Nothing the model proposes is run.

use std::{
    fs::{File, OpenOptions},
    future::Future,
    io::{self, Write as _},
    path::Path,
};

use anyhow::{anyhow, bail};
use evren_client::{
    auth::ApiKey,
    chat::{ChatError, ChatMessage, ChatRequest},
    client::EvrenClient,
    error::EvrenError,
    keystore::{KeyStore, KeyStoreError},
    tool_calls::{ToolCallError, collect_turn},
};

use super::args::{LiveOptions, ModelSelection};
use super::report::{ReportMeta, clean_model, render};
use super::runner::{EvalRequest, Measurement, Turn, TurnFailure, TurnSource, measure};
use super::scenarios::SCENARIOS;
use super::score::ObservedCall;

/// Answer length cap. Thinking is off, so this only has to fit a few calls.
const MAX_TOKENS: u32 = 2048;

const KEY_REFUSED: &str = "EVREN anahtarı kabul etmedi. Kayıtlı anahtarı kontrol edin.";
const NO_KEY: &str =
    "Kayıtlı bir EVREN anahtarı bulunamadı. Önce anahtarınızı `evren-ajan login` ile kaydedin.";
const NO_MODELS: &str =
    "EVREN araç çağrısını destekleyen bir model bildirmedi. Ölçülecek modeli --model ile belirtin.";

/// Turns a gateway error into what the runner should do next.
pub(crate) fn failure_from_evren_error(error: &EvrenError) -> TurnFailure {
    match error {
        EvrenError::TermsNotAccepted | EvrenError::InsufficientCredits | EvrenError::Connection => {
            TurnFailure::Stop(error.user_message())
        }
        EvrenError::Unexpected {
            status: 401 | 403, ..
        } => TurnFailure::Stop(KEY_REFUSED),
        _ => TurnFailure::Request(error.user_message()),
    }
}

pub(crate) fn failure_from_chat_error(error: &ChatError) -> TurnFailure {
    match error {
        ChatError::Api(error) => failure_from_evren_error(error),
        other => TurnFailure::Request(other.user_message()),
    }
}

/// Unreadable calls count against the model; a stream that broke is just a failed request.
pub(crate) fn failure_from_tool_call_error(error: &ToolCallError) -> TurnFailure {
    match error {
        ToolCallError::Stream(error) => failure_from_chat_error(error),
        ToolCallError::Incomplete
        | ToolCallError::MissingFinishReason
        | ToolCallError::UnknownFinishReason
        | ToolCallError::Truncated => TurnFailure::Request(error.user_message()),
        _ => TurnFailure::BadCall,
    }
}

/// Asks the real gateway through the policy-backed client, reusing the
/// streaming client and the tool call assembler.
pub struct LiveSource<'a> {
    client: &'a EvrenClient,
}

impl TurnSource for LiveSource<'_> {
    fn ask(
        &self,
        request: EvalRequest<'_>,
    ) -> impl Future<Output = Result<Turn, TurnFailure>> + Send {
        async move {
            let chat = ChatRequest::new(
                request.model,
                vec![
                    ChatMessage::system(request.system),
                    ChatMessage::user(request.user),
                ],
            )
            .with_tools_json(request.tools_json.as_bytes())
            .map_err(|error| failure_from_chat_error(&error))?
            .with_thinking(false)
            .with_max_tokens(MAX_TOKENS);

            let mut stream = self
                .client
                .chat_stream(&chat)
                .await
                .map_err(|error| failure_from_chat_error(&error))?;
            let remaining_tokens = stream.remaining_tokens();
            let turn = collect_turn(&mut stream)
                .await
                .map_err(|error| failure_from_tool_call_error(&error))?;

            Ok(Turn {
                calls: turn
                    .calls
                    .iter()
                    .map(|call| ObservedCall {
                        name: call.name().to_owned(),
                        arguments: call.arguments().clone(),
                    })
                    .collect(),
                remaining_tokens,
            })
        }
    }
}

/// What the live command needs from the outside world, so tests need neither a
/// terminal nor the credential store.
pub trait LiveEnv {
    /// Shows the notice and returns true only when the user agreed.
    fn confirm(&mut self, notice: &str) -> io::Result<bool>;
    fn load_key(&mut self) -> Result<Option<ApiKey>, KeyStoreError>;
}

pub struct TerminalEnv;

impl LiveEnv for TerminalEnv {
    fn confirm(&mut self, notice: &str) -> io::Result<bool> {
        let mut out = io::stdout().lock();
        write!(out, "{notice}")?;
        out.flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        Ok(matches!(
            answer.trim().to_lowercase().as_str(),
            "e" | "evet"
        ))
    }

    fn load_key(&mut self) -> Result<Option<ApiKey>, KeyStoreError> {
        KeyStore::native()?.load()
    }
}

fn confirmation_notice(options: &LiveOptions) -> String {
    let models = match &options.models {
        ModelSelection::Named(ids) => format!("{} model", ids.len()),
        ModelSelection::AllToolCapable => "araç çağrısını destekleyen her model".to_owned(),
    };
    let requests = SCENARIOS.len() * usize::from(options.repeat);
    format!(
        "Canlı araç çağrısı ölçümü\n\
         \n\
         - Ölçülecek: {models}\n\
         - Her model için {requests} istek ({} senaryo x {} tekrar) EVREN'e gönderilir.\n\
         - İstekler günlük token kotanızdan harcar.\n\
         - İstekler yalnızca bu ölçüm için hazırlanmış kurgusal örnekler içerir. \
         Dosyalarınıza erişilmez; modelin önerdiği araçlar çalıştırılmaz.\n\
         - Kayıtlı EVREN anahtarınız kullanılır. Kullanım şartları kabul edilmemişse ölçüm \
         durur; şartlar sizin yerinize kabul edilmez.\n\
         \n\
         Başlatmak için e yazıp Enter'a basın (vazgeçmek için yalnızca Enter): ",
        SCENARIOS.len(),
        options.repeat,
    )
}

/// Creates the report file, refusing to replace an existing one. It is made
/// before the first request so a bad path does not waste quota.
fn create_report_file(path: &Path) -> anyhow::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                anyhow!("Bu adlı rapor dosyası zaten var; üzerine yazılmadı. Başka bir ad verin.")
            } else {
                anyhow!(
                    "Rapor dosyası oluşturulamadı. Klasörün var olduğunu ve yazılabildiğini kontrol edin."
                )
            }
        })
}

/// Runs the live measurement after the user's explicit go-ahead.
pub fn run_live(options: &LiveOptions, env: &mut dyn LiveEnv) -> anyhow::Result<()> {
    let agreed = env
        .confirm(&confirmation_notice(options))
        .map_err(|_| anyhow!("Yanıtınız okunamadı. Ölçüm başlatılmadı."))?;
    if !agreed {
        println!("Ölçüm başlatılmadı. EVREN'e hiçbir istek gönderilmedi.");
        return Ok(());
    }

    let key = match env.load_key() {
        Ok(Some(key)) => key,
        Ok(None) => bail!("{NO_KEY}"),
        Err(error) => bail!("{error}"),
    };
    let client = EvrenClient::new(key).map_err(|error| anyhow!("{}", error.user_message()))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| anyhow!("Ölçüm hazırlanamadı. Sorun sürerse BT birimine bildirin."))?;
    let mut report_file = options
        .report_path
        .as_deref()
        .map(create_report_file)
        .transpose()?;

    let measurement = runtime.block_on(async {
        let models = resolve_models(&client, &options.models).await?;
        let source = LiveSource { client: &client };
        Ok::<_, anyhow::Error>(
            measure(&source, &models, options.repeat, |model| {
                println!("Ölçülüyor: {}", clean_model(model));
            })
            .await,
        )
    })?;

    finish(&measurement, options, report_file.as_mut())
}

async fn resolve_models(
    client: &EvrenClient,
    selection: &ModelSelection,
) -> anyhow::Result<Vec<String>> {
    match selection {
        ModelSelection::Named(ids) => Ok(ids.clone()),
        ModelSelection::AllToolCapable => {
            let listed = client
                .list_models()
                .await
                .map_err(|error| anyhow!("{}", error.user_message()))?;
            let mut ids: Vec<String> = listed
                .into_iter()
                .filter(|model| model.supports_tools())
                .map(|model| model.id)
                .collect();
            ids.sort();
            ids.dedup();
            if ids.is_empty() {
                bail!("{NO_MODELS}");
            }
            Ok(ids)
        }
    }
}

fn finish(
    measurement: &Measurement,
    options: &LiveOptions,
    report_file: Option<&mut File>,
) -> anyhow::Result<()> {
    let text = render(
        &measurement.reports,
        &ReportMeta {
            scenarios: SCENARIOS.len(),
            repeat: options.repeat,
            stopped: measurement.stopped,
        },
    );
    println!();
    print!("{text}");

    if let (Some(file), Some(path)) = (report_file, options.report_path.as_deref()) {
        file.write_all(text.as_bytes())
            .and_then(|()| file.flush())
            .map_err(|_| anyhow!("Rapor dosyasına yazılamadı."))?;
        println!("\nRapor kaydedildi: {}", path.display());
    }

    match measurement.stopped {
        Some(reason) => Err(anyhow!("Ölçüm yarıda kesildi. {reason}")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, path::PathBuf};

    use super::*;

    struct FakeEnv {
        agree: bool,
        key: fn() -> Result<Option<ApiKey>, KeyStoreError>,
        notice: Option<String>,
        key_loads: Cell<u32>,
    }

    impl FakeEnv {
        fn new(agree: bool, key: fn() -> Result<Option<ApiKey>, KeyStoreError>) -> Self {
            Self {
                agree,
                key,
                notice: None,
                key_loads: Cell::new(0),
            }
        }
    }

    impl LiveEnv for FakeEnv {
        fn confirm(&mut self, notice: &str) -> io::Result<bool> {
            self.notice = Some(notice.to_owned());
            Ok(self.agree)
        }

        fn load_key(&mut self) -> Result<Option<ApiKey>, KeyStoreError> {
            self.key_loads.set(self.key_loads.get() + 1);
            (self.key)()
        }
    }

    fn options(report_path: Option<PathBuf>) -> LiveOptions {
        LiveOptions {
            models: ModelSelection::Named(vec!["model-a".to_owned(), "model-b".to_owned()]),
            repeat: 2,
            report_path,
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("evren-eval-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn gateway_errors_are_mapped_to_what_the_runner_should_do() {
        use EvrenError::*;
        for error in [TermsNotAccepted, InsufficientCredits, Connection] {
            assert_eq!(
                failure_from_evren_error(&error),
                TurnFailure::Stop(error.user_message())
            );
        }
        for status in [401, 403] {
            assert_eq!(
                failure_from_evren_error(&Unexpected { status }),
                TurnFailure::Stop(KEY_REFUSED)
            );
        }
        for error in [
            RateLimited { retry_after: None },
            ModelCapacityExhausted { retry_after: None },
            ServiceBusy { retry_after: None },
            ExecutionUnknown,
            Unexpected { status: 500 },
            Unexpected { status: 404 },
        ] {
            assert_eq!(
                failure_from_evren_error(&error),
                TurnFailure::Request(error.user_message())
            );
        }
    }

    #[test]
    fn stream_errors_and_tool_call_errors_are_mapped() {
        assert_eq!(
            failure_from_chat_error(&ChatError::Api(EvrenError::TermsNotAccepted)),
            TurnFailure::Stop(EvrenError::TermsNotAccepted.user_message())
        );
        for error in [
            ChatError::Interrupted,
            ChatError::TimedOut,
            ChatError::Malformed,
        ] {
            assert_eq!(
                failure_from_chat_error(&error),
                TurnFailure::Request(error.user_message())
            );
        }
        assert_eq!(
            failure_from_tool_call_error(&ToolCallError::Stream(ChatError::Api(
                EvrenError::InsufficientCredits
            ))),
            TurnFailure::Stop(EvrenError::InsufficientCredits.user_message())
        );
        for error in [
            ToolCallError::Incomplete,
            ToolCallError::MissingFinishReason,
            ToolCallError::Truncated,
        ] {
            assert_eq!(
                failure_from_tool_call_error(&error),
                TurnFailure::Request(error.user_message())
            );
        }
        for error in [
            ToolCallError::InvalidArguments,
            ToolCallError::MissingName,
            ToolCallError::DuplicateId,
            ToolCallError::NoCalls,
        ] {
            assert_eq!(failure_from_tool_call_error(&error), TurnFailure::BadCall);
        }
    }

    #[test]
    fn the_notice_explains_cost_data_and_terms_in_turkish() {
        let notice = confirmation_notice(&options(None));
        assert!(notice.contains("2 model"));
        assert!(notice.contains(&format!("{} istek", SCENARIOS.len() * 2)));
        assert!(notice.contains("token kotanızdan"));
        assert!(notice.contains("kurgusal"));
        assert!(notice.contains("Dosyalarınıza erişilmez"));
        assert!(notice.contains("şartlar sizin yerinize kabul edilmez"));

        let all = confirmation_notice(&LiveOptions {
            models: ModelSelection::AllToolCapable,
            repeat: 1,
            report_path: None,
        });
        assert!(all.contains("her model"));
    }

    #[test]
    fn declining_sends_nothing_and_touches_neither_the_key_nor_the_report_file() {
        let path = temp_path("declined.md");
        let _ = std::fs::remove_file(&path);
        let mut env = FakeEnv::new(false, || panic!("the key must not be read"));

        run_live(&options(Some(path.clone())), &mut env).expect("declining is not an error");

        assert!(env.notice.is_some());
        assert_eq!(env.key_loads.get(), 0);
        assert!(!path.exists());
    }

    #[test]
    fn a_missing_key_is_reported_in_turkish() {
        let mut env = FakeEnv::new(true, || Ok(None));
        let error = run_live(&options(None), &mut env).unwrap_err();
        assert!(error.to_string().contains("anahtarı bulunamadı"));
        assert_eq!(env.key_loads.get(), 1);
    }

    #[test]
    fn a_credential_store_failure_is_reported_without_a_fallback() {
        let mut env = FakeEnv::new(true, || Err(KeyStoreError::AccessDenied));
        let error = run_live(&options(None), &mut env).unwrap_err();
        assert_eq!(error.to_string(), KeyStoreError::AccessDenied.to_string());
    }

    #[test]
    fn an_existing_report_file_stops_the_run_before_any_request() {
        let path = temp_path("existing.md");
        std::fs::write(&path, "eski içerik").unwrap();
        let mut env = FakeEnv::new(true, || {
            Ok(Some(ApiKey::new("evren_llm_fake-key").unwrap()))
        });

        let error = run_live(&options(Some(path.clone())), &mut env).unwrap_err();

        assert!(error.to_string().contains("zaten var"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "eski içerik");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_report_file_is_created_new_and_written() {
        let path = temp_path("fresh.md");
        let _ = std::fs::remove_file(&path);
        let measurement = Measurement {
            reports: Vec::new(),
            stopped: None,
        };

        let mut file = create_report_file(&path).expect("created");
        finish(&measurement, &options(Some(path.clone())), Some(&mut file)).expect("finished");
        drop(file);

        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.starts_with("# Araç çağrısı ölçüm raporu"));
        assert!(create_report_file(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_stopped_measurement_still_writes_its_partial_report_and_then_fails() {
        let path = temp_path("stopped.md");
        let _ = std::fs::remove_file(&path);
        let measurement = Measurement {
            reports: Vec::new(),
            stopped: Some("Kredi yetersiz."),
        };

        let mut file = create_report_file(&path).expect("created");
        let error = finish(&measurement, &options(Some(path.clone())), Some(&mut file))
            .expect_err("a stopped run is an error");
        drop(file);

        assert!(error.to_string().contains("Kredi yetersiz."));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("Ölçüm yarıda kesildi")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_report_directory_error_is_turkish() {
        let path = temp_path("no-such-dir").join("rapor.md");
        let error = create_report_file(&path).unwrap_err();
        assert!(error.to_string().contains("Rapor dosyası oluşturulamadı"));
    }
}
