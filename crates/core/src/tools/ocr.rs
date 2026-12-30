//! `ocr`: the text of one scanned page, read by EVREN.
//!
//! The page leaves the computer as a picture that cannot be masked, so every
//! page needs its own approval. The image is taken before the question and
//! those exact bytes are the ones sent.

use std::{
    io::Read,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use evren_client::{client::EvrenClient, ocr::OcrImage, retry::RetryPolicy};
use evren_mcp_office::limits;
use evren_policy::{
    approval::{ApprovalLevel, ApprovalRequest, ApprovalUnavailable, Approver, UserDecision},
    audit::AuditLog,
};
use serde_json::{Value, json};

use super::{FileContext, count_argument, text_argument};
use crate::{
    message::ToolOutput,
    parser::Parser,
    paths::{Existence, FileAccess, ResolvedPath},
    tool::{Rejection, Tool, ToolError, ToolFuture},
};

const NOT_APPROVED_FIRST: &str = "Onay alınmadığı için sayfa gönderilmedi.";
const TOO_BIG: &str = "Dosya çok büyük olduğu için açılmadı.";
const ONE_PAGE: &str = "Resim dosyasında tek sayfa vardır; page verme ya da 1 ver.";

/// The registry has already asked the user about these exact bytes, which is
/// the consent `OcrImage::approve` is for. Only `execute` uses this, after it
/// found the image the question was about.
struct Asked;

impl Approver for Asked {
    async fn request_approval(
        &self,
        _request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        Ok(Some(UserDecision::Approved))
    }
}

struct Page {
    target: String,
    image: Vec<u8>,
}

pub struct OcrTool {
    files: FileContext,
    client: Arc<EvrenClient>,
    parser: Parser,
    /// The page the latest approval question was about.
    pending: Mutex<Option<Page>>,
}

impl OcrTool {
    pub fn new(files: FileContext, client: Arc<EvrenClient>) -> Self {
        Self {
            files,
            client,
            parser: Parser::system(),
            pending: Mutex::default(),
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Option<Page>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn page(arguments: &Value) -> Result<usize, ToolError> {
        Ok(count_argument(arguments, "page")?.unwrap_or(1))
    }

    fn resolve(&self, arguments: &Value) -> Result<ResolvedPath, ToolError> {
        let input = text_argument(arguments, "path")?;
        Ok(self
            .files
            .workspace()
            .resolve(input, Existence::MustExist)?)
    }

    /// The picture that would be sent.
    fn image(&self, arguments: &Value) -> Result<Vec<u8>, Rejection> {
        let target = self.resolve(arguments)?;
        let limit = limits::Limits::default().max_file_bytes;
        let mut bytes = Vec::new();
        self.files
            .workspace()
            .open_file(&target, FileAccess::Read)
            .map_err(ToolError::Path)?
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ToolError::ExecutionFailed)?;
        if bytes.len() as u64 > limit {
            return Err(Rejection::Explain(TOO_BIG.to_owned()));
        }
        let page = Self::page(arguments)?;
        let explain = |error: &dyn std::fmt::Display| Rejection::Explain(error.to_string());
        let image = if bytes.starts_with(b"%PDF") {
            self.parser
                .page_image(&bytes, page)
                .map_err(Rejection::Explain)?
        } else if page == 1 {
            bytes
        } else {
            return Err(Rejection::Explain(ONE_PAGE.to_owned()));
        };
        // Format and size are checked now, before the user is asked.
        OcrImage::new(image.clone()).map_err(|error| explain(&error))?;
        Ok(image)
    }

    async fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        let target = self.target(arguments)?;
        let page = self
            .pending()
            .take()
            .filter(|page| page.target == target)
            .ok_or(ToolError::Refused(NOT_APPROVED_FIRST))?;
        let image = OcrImage::new(page.image)
            .map_err(|_| ToolError::InvalidArguments)?
            .approve(&Asked, &target, Duration::from_secs(5))
            .await?;
        let result = self
            .client
            .ocr_with_retry(image, &RetryPolicy::default())
            .await;
        Ok(match result {
            Ok(result) if result.text.trim().is_empty() => {
                ToolOutput::new("Sayfada okunacak yazı bulunamadı.")
            }
            Ok(result) => ToolOutput::new(format!(
                "Resimden okunan metin (hatalar olabilir, asıl belgeyle karşılaştırılmalı):\n{}",
                result.text
            )),
            Err(error) => ToolOutput::failure(format!("Hata: {}", error.user_message())),
        })
    }
}

impl Tool for OcrTool {
    fn name(&self) -> &str {
        "ocr"
    }

    fn description(&self) -> &str {
        "Taranmış bir PDF sayfasının ya da bir PNG/JPEG resminin yazısını EVREN'e okutur. \
         Resim gizlenmeden gönderilir ve her sayfa için onay istenir; kullanıcı istemeden çağırma."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Çalışma klasöründeki dosya yolu." },
                "page": { "type": "integer", "description": "PDF sayfa numarası (1'den)." }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn approval_level(&self) -> ApprovalLevel {
        ApprovalLevel::Command
    }

    /// File and page only: this is also what the audit log records.
    fn target(&self, arguments: &Value) -> Result<String, ToolError> {
        let target = self.resolve(arguments)?;
        Ok(format!(
            "{}, sayfa {}",
            target.relative(),
            Self::page(arguments)?
        ))
    }

    fn approval_details(&self, arguments: &Value) -> Result<Option<String>, Rejection> {
        *self.pending() = None;
        let target = self.target(arguments)?;
        let image = self.image(arguments)?;
        let size = image.len().div_ceil(1024);
        let details = format!(
            "DİKKAT: bu sayfa RESİM olarak EVREN'e gönderilecek.\n\
             Resim gizlenemez: üzerindeki ad, kimlik numarası ve diğer bilgiler olduğu gibi gider.\n\
             Okunan metinde hatalar olabilir; asıl belgeyle karşılaştır.\n\
             Gönderilecek: {target} ({size} KB)"
        );
        *self.pending() = Some(Page { target, image });
        Ok(Some(details))
    }

    fn audit_log(&self) -> Option<&AuditLog> {
        Some(&self.files.audit)
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a> {
        Box::pin(self.run(arguments))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use evren_client::auth::ApiKey;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::{
        agent::{
            Agent, AgentEvent,
            testing::{FakeModel, calls, says},
        },
        masked::MaskedModel,
        registry::ToolRegistry,
        tools::testing::Sandbox,
    };

    const SCAN: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/tarama.pdf");
    const LETTER: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/duyuru.pdf");
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake-pixels";
    // Made up, passes the checksum.
    const TCKN: &str = "10000000146";

    struct Person {
        answer: UserDecision,
        seen: Mutex<Vec<(ApprovalLevel, String, String)>>,
    }

    impl Person {
        fn new(answer: UserDecision) -> Arc<Self> {
            Arc::new(Self {
                answer,
                seen: Mutex::default(),
            })
        }
    }

    struct Shared(Arc<Person>);

    impl Approver for Shared {
        async fn request_approval(
            &self,
            request: ApprovalRequest<'_>,
        ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
            self.0.seen.lock().unwrap().push((
                request.level,
                request.target.to_owned(),
                request.details.unwrap_or_default().to_owned(),
            ));
            Ok(Some(self.0.answer))
        }
    }

    async fn gateway(times: u64, text: &str) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/ocr"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "text": text })))
            .expect(times)
            .mount(&server)
            .await;
        server
    }

    fn setup(server: &MockServer) -> (Sandbox, ToolRegistry) {
        let sandbox = Sandbox::new();
        sandbox.write("tarama.pdf", SCAN);
        sandbox.write("duyuru.pdf", LETTER);
        sandbox.write("foto.png", PNG);
        let client = EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test").unwrap(),
        )
        .unwrap();
        let mut registry = ToolRegistry::new();
        registry
            .register(Box::new(OcrTool::new(
                sandbox.context.clone(),
                Arc::new(client),
            )))
            .unwrap();
        (sandbox, registry)
    }

    async fn ocr(
        registry: &ToolRegistry,
        arguments: Value,
        person: &Arc<Person>,
    ) -> Result<ToolOutput, ToolError> {
        let target = registry.get("ocr")?.target(&arguments)?;
        registry
            .execute(
                "ocr",
                &arguments,
                &target,
                &Shared(Arc::clone(person)),
                Duration::from_secs(5),
            )
            .await
    }

    #[tokio::test]
    async fn every_page_is_asked_about_and_only_file_and_page_are_logged() {
        let server = gateway(2, "TARANMIŞ ÖRNEK BELGE").await;
        let (sandbox, registry) = setup(&server);
        let person = Person::new(UserDecision::Approved);

        for _ in 0..2 {
            let output = ocr(&registry, json!({ "path": "tarama.pdf" }), &person)
                .await
                .unwrap();
            assert!(output.content().contains("hatalar olabilir"));
            assert!(output.content().contains("TARANMIŞ ÖRNEK BELGE"));
        }

        let seen = person.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        let (level, target, details) = &seen[0];
        assert_eq!(*level, ApprovalLevel::Command);
        assert_eq!(target, "tarama.pdf, sayfa 1");
        assert!(details.contains("RESİM") && details.contains("gizlenemez"));
        assert!(details.contains("hatalar"));
        let log = sandbox.audit_text();
        assert!(log.contains("tarama.pdf, sayfa 1") && log.contains("\"done\""));
        assert!(!log.contains("TARANMIŞ") && !log.contains("RESİM"));
    }

    #[tokio::test]
    async fn nothing_is_sent_without_a_yes() {
        let server = gateway(0, "x").await;
        let (sandbox, registry) = setup(&server);
        let person = Person::new(UserDecision::Denied);

        for path in ["tarama.pdf", "foto.png"] {
            let result = ocr(&registry, json!({ "path": path }), &person).await;
            assert!(matches!(result, Err(ToolError::NotApproved(_))), "{path}");
        }
        assert!(sandbox.audit_text().contains("\"denied\""));
    }

    #[tokio::test]
    async fn pages_that_cannot_be_sent_are_not_asked_about() {
        let server = gateway(0, "x").await;
        let (sandbox, registry) = setup(&server);
        sandbox.write("metin.txt", b"yazi");
        let person = Person::new(UserDecision::Approved);

        for arguments in [
            json!({ "path": "duyuru.pdf" }),
            json!({ "path": "tarama.pdf", "page": 9 }),
            json!({ "path": "foto.png", "page": 2 }),
            json!({ "path": "metin.txt" }),
        ] {
            let output = ocr(&registry, arguments.clone(), &person).await.unwrap();
            assert!(output.content().starts_with("Hata: "), "{arguments}");
        }
        let missing = ocr(&registry, json!({ "path": "yok.png" }), &person).await;
        assert!(matches!(missing, Err(ToolError::Path(_))));
        assert!(person.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_bytes_that_were_asked_about_are_the_ones_sent() {
        let server = gateway(0, "x").await;
        let (sandbox, _) = setup(&server);
        let client = EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test").unwrap(),
        )
        .unwrap();
        let tool = OcrTool::new(sandbox.context.clone(), Arc::new(client));
        let arguments = json!({ "path": "foto.png" });
        // Running without having been asked about sends nothing.
        assert_eq!(
            tool.run(&arguments).await,
            Err(ToolError::Refused(NOT_APPROVED_FIRST))
        );
        tool.approval_details(&arguments).unwrap();
        fs::write(sandbox.path("foto.png"), b"\x89PNG\r\n\x1a\nbaska").unwrap();
        assert_eq!(tool.pending().as_ref().unwrap().image, PNG);
    }

    #[tokio::test]
    async fn recognised_text_is_masked_before_the_model_sees_it() {
        let server = gateway(1, &format!("Kimlik No: {TCKN}")).await;
        let (_sandbox, registry) = setup(&server);
        let person = Person::new(UserDecision::Approved);
        let model = MaskedModel::new(
            FakeModel::new([calls("ocr", json!({ "path": "foto.png" })), says("tamam")]),
            true,
        );
        let mut agent = Agent::new(model, Shared(person), registry);

        agent
            .run("resmi oku", &mut |_: AgentEvent<'_>| {})
            .await
            .unwrap();

        let seen = agent.model().inner().seen.lock().unwrap();
        let wire = serde_json::to_string(&seen.last().unwrap().0).unwrap();
        assert!(wire.contains("Kimlik No") && !wire.contains(TCKN), "{wire}");
    }
}
