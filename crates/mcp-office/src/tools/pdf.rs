//! PDF files, read only.

use serde_json::{Value, json};

use super::{Tool, failure, optional_number, read_file};
use crate::{
    pdf::{self, PageKind, Request},
    server::{Failure, OfficeFiles, OfficeTool},
};

const OCR_HINT: &str = "Taranmış ya da çözülemeyen sayfaları yalnız ocr aracı okuyabilir: her \
     sayfa için kullanıcıdan onay istenir ve sayfa resmi gizlenmeden EVREN'e gönderilir. \
     Kullanıcı istemeden çağırma.";

fn read(arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
    let bytes = read_file(arguments, files)?;
    let mut request = Request::default();
    if let Some(page) = optional_number(arguments, "page")? {
        request.first_page = page;
    }
    request.last_page = optional_number(arguments, "last_page")?;
    let document = pdf::read(&bytes, request).map_err(failure)?;
    let mut out = document.to_text();
    if document
        .pages
        .iter()
        .any(|page| matches!(page.kind, PageKind::Scanned | PageKind::Undecodable))
    {
        out.push_str(OCR_HINT);
        out.push('\n');
    }
    Ok(out)
}

pub(super) fn tools() -> Vec<Box<dyn OfficeTool>> {
    vec![Box::new(Tool {
        name: "pdf_read",
        description: "PDF dosyasının yazılarını okur. Taranmış sayfaları belirtir.",
        properties: || {
            json!({
                "page": { "type": "integer", "description": "İlk sayfa (1'den)." },
                "last_page": { "type": "integer" }
            })
        },
        required: &[],
        summary: |_, _, _| Ok(String::new()),
        call: read,
    })]
}
