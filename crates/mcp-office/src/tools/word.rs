//! Word documents.

use serde_json::{Value, json};

use super::{Tool, failure, one_line, optional_bool, optional_number, read_file, text};
use crate::{
    server::{Failure, OfficeFiles, OfficeTool},
    word::{
        read::{self, ReadOptions},
        write::{self, Block, Edit, NewDocument, Text},
    },
};

const EXISTS: &str = "Bu adda bir dosya zaten var. Başka bir ad seç ya da kullanıcı eski \
                      belgenin tamamen değişmesini istiyorsa replace: true ver.";
const NO_FILE: &str = "Bu adda bir dosya yok. Önce list_files ile dosya adını kontrol et.";
const BAD_BLOCKS: &str = "\"blocks\" anlaşılamadı. Her öğe {\"type\":\"paragraph\",\"text\":\"...\"} \
     gibi olmalı. type: heading (level 1-6), paragraph, list (items), table (rows), page_break.";
const BAD_EDIT: &str = "Bu action için eksik ya da fazla bilgi var. replace_text: find, replace. \
     set_paragraph: block, text. insert_paragraph: after, text. set_cell: block, row, column, text.";

fn plain(content: &Text) -> String {
    match content {
        Text::Plain(content) => one_line(content),
        Text::Runs(runs) => one_line(&runs.iter().map(|run| run.text.as_str()).collect::<String>()),
    }
}

fn new_document(arguments: &Value) -> Result<NewDocument, Failure> {
    if !text(arguments, "path")?.to_lowercase().ends_with(".docx") {
        return Err("Yeni Word belgesinin adı .docx ile bitmeli.".into());
    }
    serde_json::from_value(json!({ "blocks": arguments["blocks"] })).map_err(|_| BAD_BLOCKS.into())
}

/// The whole new document, one item a line.
fn describe_new(arguments: &Value, exists: bool) -> Result<String, Failure> {
    let document = new_document(arguments)?;
    let replace = optional_bool(arguments, "replace")?.unwrap_or(false);
    let path = one_line(text(arguments, "path")?);
    let mut lines = vec![match (exists, replace) {
        (false, _) => format!("Yeni Word belgesi oluşturulacak: {path}"),
        (true, true) => {
            format!("DİKKAT: var olan {path} belgesinin TÜMÜ aşağıdakiyle değiştirilecek.")
        }
        (true, false) => return Err(EXISTS.into()),
    }];
    for block in &document.blocks {
        match block {
            Block::Heading {
                level, text, align, ..
            } => lines.push(format!(
                "[Başlık {level}{}] {}",
                aligned(*align),
                plain(text)
            )),
            Block::Paragraph { text, align } => {
                lines.push(format!("[Paragraf{}] {}", aligned(*align), plain(text)));
            }
            Block::List { numbered, items } => {
                for (number, item) in (1..).zip(items) {
                    let mark = if *numbered {
                        format!("{number}.")
                    } else {
                        "•".to_owned()
                    };
                    lines.push(format!("[Liste] {mark} {}", plain(item)));
                }
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    let cells: Vec<String> = row.iter().map(plain).collect();
                    lines.push(format!("[Tablo] {}", cells.join(" | ")));
                }
            }
            Block::PageBreak => lines.push("[Sayfa sonu]".to_owned()),
        }
    }
    Ok(lines.join("\n"))
}

fn aligned(align: write::Align) -> &'static str {
    match align {
        write::Align::Left => "",
        write::Align::Center => ", ortalı",
        write::Align::Right => ", sağa dayalı",
        write::Align::Justify => ", iki yana yaslı",
    }
}

fn create(arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
    let document = new_document(arguments)?;
    let replace = optional_bool(arguments, "replace")?.unwrap_or(false);
    let path = text(arguments, "path")?;
    let existed = files.read(path).is_ok();
    if existed && !replace {
        return Err(EXISTS.into());
    }
    let bytes = write::create(&document).map_err(failure)?;
    files.write(path, &bytes)?;
    Ok(if existed {
        "Belge yenisiyle değiştirildi. Eski biçim, üstbilgi ve görseller yeni belgede yok; \
         kullanıcı /geri ile eskisine dönebilir."
            .to_owned()
    } else {
        "Belge oluşturuldu.".to_owned()
    })
}

/// The change without `path`, which is not part of it.
fn edit_of(arguments: &Value) -> Result<Edit, Failure> {
    let mut change = arguments.clone();
    if let Some(change) = change.as_object_mut() {
        change.remove("path");
        change.retain(|_, value| !value.is_null());
    }
    serde_json::from_value(change).map_err(|_| BAD_EDIT.into())
}

fn describe_edit(arguments: &Value, exists: bool) -> Result<String, Failure> {
    if !exists {
        return Err(NO_FILE.into());
    }
    let change = match edit_of(arguments)? {
        Edit::ReplaceText { find, replace } if replace.is_empty() => {
            format!("Silinecek metin: \"{}\"", one_line(&find))
        }
        Edit::ReplaceText { find, replace } => format!(
            "\"{}\" yerine \"{}\" yazılacak.",
            one_line(&find),
            one_line(&replace)
        ),
        Edit::SetParagraph { block, text } => {
            format!("{block}. paragrafın yeni metni: \"{}\"", plain(&text))
        }
        Edit::InsertParagraph { after, text, .. } => format!(
            "{after}. bloktan sonra yeni paragraf eklenecek: \"{}\"",
            plain(&text)
        ),
        Edit::SetCell {
            block,
            row,
            column,
            text,
        } => format!(
            "{block}. tabloda {row}. satır {column}. sütun: \"{}\"",
            plain(&text)
        ),
    };
    let path = one_line(text(arguments, "path")?);
    Ok(format!("Var olan belge değiştirilecek: {path}\n{change}"))
}

fn edit(arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
    let change = edit_of(arguments)?;
    let bytes = read_file(arguments, files)?;
    let bytes = write::edit(&bytes, &change).map_err(failure)?;
    files.write(text(arguments, "path")?, &bytes)?;
    Ok("Değişiklik kaydedildi; belgenin kalanı aynı kaldı.".to_owned())
}

fn read_document(arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
    let bytes = read_file(arguments, files)?;
    let options = ReadOptions {
        start: optional_number(arguments, "start")?.unwrap_or(0),
        max_chars: 0,
    };
    let document = read::read(&bytes, options).map_err(failure)?;
    let mut out = document.text;
    if document.has_macros {
        out.push_str("\nUyarı: belgede makro var; okunabilir ama değiştirilemez.");
    }
    Ok(out)
}

fn text_or_runs() -> Value {
    json!({ "type": "string" })
}

pub(super) fn tools() -> Vec<Box<dyn OfficeTool>> {
    vec![
        Box::new(Tool {
            name: "word_read",
            description: "Word (.docx) belgesini okur. Her paragraf ve tablo [numara] ile başlar.",
            properties: || json!({ "start": { "type": "integer", "description": "Devam için karakter konumu." } }),
            required: &[],
            summary: |_, _| Ok(String::new()),
            call: read_document,
        }),
        Box::new(Tool {
            name: "word_create",
            description: "Yeni Word belgesi (.docx) oluşturur: resmi yazı, tutanak, dilekçe. Var olan dosyanın yerine yalnız replace: true ile yazar.",
            properties: || {
                json!({
                    "blocks": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "type": { "enum": ["heading", "paragraph", "list", "table", "page_break"] },
                                "text": text_or_runs(),
                                "level": { "type": "integer", "description": "heading: 1-6." },
                                "align": { "enum": ["left", "center", "right", "justify"] },
                                "items": { "type": "array", "items": text_or_runs() },
                                "numbered": { "type": "boolean" },
                                "rows": { "type": "array", "items": { "type": "array", "items": text_or_runs() } },
                                "header": { "type": "boolean", "description": "table: ilk satır başlık." }
                            },
                            "required": ["type"]
                        }
                    },
                    "replace": { "type": "boolean" }
                })
            },
            required: &["blocks"],
            summary: describe_new,
            call: create,
        }),
        Box::new(Tool {
            name: "word_edit",
            description: "Var olan Word belgesinde tek bir değişiklik yapar; kalanı korunur. Numaralar word_read'deki [numara]lardır. Metin değiştirmek için replace_text kullan.",
            properties: || {
                json!({
                    "action": { "enum": ["replace_text", "set_paragraph", "insert_paragraph", "set_cell"] },
                    "find": { "type": "string", "description": "Belgede bir kez geçen metin." },
                    "replace": { "type": "string" },
                    "text": text_or_runs(),
                    "block": { "type": "integer" },
                    "after": { "type": "integer", "description": "0 en başa ekler." },
                    "row": { "type": "integer" },
                    "column": { "type": "integer" }
                })
            },
            required: &["action"],
            summary: describe_edit,
            call: edit,
        }),
    ]
}
