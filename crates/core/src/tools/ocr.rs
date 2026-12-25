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

use evren_client::{
    client::EvrenClient,
    ocr::OcrImage,
    retry::RetryPolicy,
};
use evren_mcp_office::{limits, pdf};
use evren_policy::{
    approval::{ApprovalLevel, ApprovalRequest, ApprovalUnavailable, Approver, UserDecision},
    audit::AuditLog,
};
use serde_json::{Value, json};

use super::{FileContext, count_argument, text_argument};
use crate::{
    message::ToolOutput,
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
    /// The page the latest approval question was about.
    pending: Mutex<Option<Page>>,
}

impl OcrTool {
    pub fn new(files: FileContext, client: Arc<EvrenClient>) -> Self {
        Self {
            files,
            client,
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
            pdf::page_image(&bytes, page)
                .map_err(|error| explain(&error))?
                .bytes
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

