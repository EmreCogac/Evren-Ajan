//! Word documents.

use std::cmp::Reverse;

use serde_json::{Value, json};

use super::{Tool, failure, one_line, optional_bool, optional_number, read_file, text};
use crate::{
    server::{Failure, OfficeFiles, OfficeTool},
    word::{
        WordError,
        read::{self, ReadOptions},
        write::{self, Block, Edit, NewDocument, Table, Text},
    },
};

const EXISTS: &str = "Bu adda bir dosya zaten var. Başka bir ad seç ya da kullanıcı eski \
                      belgenin tamamen değişmesini istiyorsa replace: true ver.";
const NO_FILE: &str = "Bu adda bir dosya yok. Önce list_files ile dosya adını kontrol et.";
const BAD_BLOCKS: &str = "\"blocks\" anlaşılamadı. Her öğe {\"type\":\"paragraph\",\"text\":\"...\"} \
     gibi olmalı. type: heading (level 1-6), paragraph, list (items), table (rows), page_break.";
const BAD_EDIT: &str = "Bu action için eksik ya da fazla bilgi var. replace_text: find, replace. \
     set_paragraph: block, text. insert_paragraph: after, text. set_cell: block, row, column, text. \
     insert_rows: block, after, rows. insert_table: after, table.";
const BAD_LAYOUT: &str = "Sayfa ayarı ya da tablo anlaşılamadı. margin_cm 0.5-5, \
     paragraph_spacing_pt 0-72, line_spacing 0.8-3 arası sayı olmalı; tabloda column_widths \
     her sütun için 1-1000 arası bir sayı olmalı.";
const MAX_CHANGES: usize = 50;
const SAME_PLACE: &str = "Aynı paragraf ya da hücre listede birden fazla değişiklikle \
     değiştiriliyor; biri diğerini silerdi. O yer için tek set_paragraph ya da set_cell ver.";
const OTHER_PATH: &str = "\"changes\" içindeki her değişiklik aynı belgeye aittir; başka bir \
     dosya için ayrı bir çağrı yap.";
const BAD_CHANGES: &str = "\"changes\" 1 ile 50 arasında değişiklik listesi olmalı; yanında yalnız \
     path verilir. Birden çok değişiklikte insert_paragraph \"like\" almaz, aynı tabloya iki \
     insert_rows varsa \"like\" verilmez.";
/// The arguments of `word_create` that describe the page.
const LAYOUT: [&str; 4] = [
    "margin_cm",
    "paragraph_spacing_pt",
    "line_spacing",
    "page_numbers",
];

fn plain(content: &Text) -> String {
    match content {
        Text::Plain(content) => one_line(content),
        Text::Runs(runs) => {
            let mut shown = one_line(&runs.iter().map(|run| run.text.as_str()).collect::<String>());
            for (label, wanted) in [("kalın", (true, false)), ("italik", (false, true))] {
                let parts: Vec<String> = runs
                    .iter()
                    .filter(|run| (run.bold && wanted.0) || (run.italic && wanted.1))
                    .map(|run| format!("\"{}\"", one_line(&run.text)))
                    .collect();
                if !parts.is_empty() {
                    shown.push_str(&format!(" [{label}: {}]", parts.join(", ")));
                }
            }
            shown
        }
    }
}

fn new_document(arguments: &Value) -> Result<NewDocument, Failure> {
    if !text(arguments, "path")?.to_lowercase().ends_with(".docx") {
        return Err("Yeni Word belgesinin adı .docx ile bitmeli.".into());
    }
    let mut document: NewDocument =
        serde_json::from_value(json!({ "blocks": arguments["blocks"] })).map_err(|_| BAD_BLOCKS)?;
    let mut layout = json!({ "blocks": [] });
    for name in LAYOUT {
        if !arguments[name].is_null() {
            layout[name] = arguments[name].clone();
        }
    }
    let layout: NewDocument = serde_json::from_value(layout).map_err(|_| BAD_LAYOUT)?;
    document.margin_cm = layout.margin_cm;
    document.paragraph_spacing_pt = layout.paragraph_spacing_pt;
    document.line_spacing = layout.line_spacing;
    document.page_numbers = layout.page_numbers;
    Ok(document)
}

/// The page settings that were asked for, in the words of the user.
fn layout_line(arguments: &Value, document: &NewDocument) -> Option<String> {
    let mut parts = Vec::new();
    for (name, label, unit) in [
        ("margin_cm", "kenar boşluğu", " cm"),
        ("paragraph_spacing_pt", "paragraf aralığı", " pt"),
        ("line_spacing", "satır aralığı", " kat"),
    ] {
        if let Some(value) = arguments[name].as_f64() {
            parts.push(format!("{label} {value}{unit}"));
        }
    }
    if let Some(numbers) = document.page_numbers {
        let form = if numbers.total { "1/3" } else { "1" };
        parts.push(format!(
            "altta sayfa numarası ({form}{})",
            aligned(numbers.align)
        ));
    }
    (!parts.is_empty()).then(|| format!("Sayfa düzeni: {}", parts.join("; ")))
}

fn describe_table(table: &Table, lines: &mut Vec<String>) {
    let mut settings = vec![format!("{} satır", table.rows.len())];
    if table.header {
        settings.push("ilk satır başlık".to_owned());
    }
    if !table.borders {
        settings.push("kenarlıksız".to_owned());
    }
    if !table.column_widths.is_empty() {
        let widths: Vec<String> = table.column_widths.iter().map(u16::to_string).collect();
        settings.push(format!("sütun genişlik oranları {}", widths.join(":")));
    }
    if !table.column_align.is_empty() {
        let columns: Vec<&str> = table.column_align.iter().map(|&a| side(a)).collect();
        settings.push(format!("sütun hizaları: {}", columns.join(", ")));
    }
    lines.push(format!("[Tablo] {}", settings.join("; ")));
    for row in &table.rows {
        let cells: Vec<String> = row
            .iter()
            .map(|cell| match cell.align {
                Some(align) => format!("{} ({})", plain(&cell.text), side(align)),
                None => plain(&cell.text),
            })
            .collect();
        lines.push(format!("[Tablo] {}", cells.join(" | ")));
    }
}

/// The whole new document, one item a line.
fn describe_new(
    arguments: &Value,
    exists: bool,
    _files: &mut dyn OfficeFiles,
) -> Result<String, Failure> {
    let document = new_document(arguments)?;
    let replace = optional_bool(arguments, "replace")?.unwrap_or(false);
    let path = one_line(text(arguments, "path")?);
    // Whatever cannot be written is refused before the user is asked.
    write::create(&document).map_err(failure)?;
    let mut lines = vec![match (exists, replace) {
        (false, _) => format!("Yeni Word belgesi oluşturulacak: {path}"),
        (true, true) => {
            format!("DİKKAT: var olan {path} belgesinin TÜMÜ aşağıdakiyle değiştirilecek.")
        }
        (true, false) => return Err(EXISTS.into()),
    }];
    lines.extend(layout_line(arguments, &document));
    for block in &document.blocks {
        match block {
            Block::Heading {
                level, text, align, ..
            } => lines.push(format!(
                "[Başlık {level}{}] {}",
                aligned(*align),
                plain(text)
            )),
            Block::Paragraph {
                text,
                align,
                first_line_indent_cm,
            } => {
                let indent = if first_line_indent_cm.is_some() {
                    ", ilk satır girintili"
                } else {
                    ""
                };
                lines.push(format!(
                    "[Paragraf{}{indent}] {}",
                    aligned(*align),
                    plain(text)
                ));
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
            Block::Table(table) => describe_table(table, &mut lines),
            Block::PageBreak => lines.push("[Sayfa sonu]".to_owned()),
        }
    }
    Ok(lines.join("\n"))
}

fn side(align: write::Align) -> &'static str {
    match align {
        write::Align::Left => "sola dayalı",
        write::Align::Center => "ortalı",
        write::Align::Right => "sağa dayalı",
        write::Align::Justify => "iki yana yaslı",
    }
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

/// One change, without `path`, which is not part of it.
fn edit_from(change: &Value) -> Result<Edit, Failure> {
    let mut change = change.clone();
    if let Some(change) = change.as_object_mut() {
        change.remove("path");
        change.retain(|_, value| !value.is_null());
        // A table is often sent as the block that word_create takes.
        if let Some(table) = change.get_mut("table").and_then(Value::as_object_mut) {
            table.remove("type");
        }
    }
    let change: Edit = serde_json::from_value(change).map_err(|_| BAD_EDIT)?;
    change.check().map_err(failure)?;
    Ok(change)
}

/// The change in the arguments themselves, or the list in `changes`.
fn edits_of(arguments: &Value) -> Result<Vec<Edit>, Failure> {
    if arguments["changes"].is_null() {
        return Ok(vec![edit_from(arguments)?]);
    }
    let alone = arguments.as_object().is_some_and(|all| {
        all.iter()
            .all(|(name, value)| name == "path" || name == "changes" || value.is_null())
    });
    let list = arguments["changes"]
        .as_array()
        .filter(|list| alone && (1..=MAX_CHANGES).contains(&list.len()))
        .ok_or(BAD_CHANGES)?;
    if list.iter().any(|change| {
        let path = &change["path"];
        !path.is_null() && *path != arguments["path"]
    }) {
        return Err(OTHER_PATH.into());
    }
    let changes = (1..)
        .zip(list)
        .map(|(number, change)| {
            edit_from(change)
                .map_err(|Failure(why)| Failure(format!("{number}. değişiklik: {why}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    check_together(&changes)?;
    Ok(changes)
}

/// `like` names a place as it was before the call, which another insertion
/// may already have moved.
fn check_together(changes: &[Edit]) -> Result<(), Failure> {
    if changes.len() == 1 {
        return Ok(());
    }
    let mut set = Vec::new();
    for change in changes {
        let place = match *change {
            Edit::SetParagraph { block, .. } => Some((block, 0, 0)),
            Edit::SetCell {
                block, row, column, ..
            } => Some((block, row, column)),
            _ => None,
        };
        if let Some(place) = place {
            if set.contains(&place) {
                return Err(SAME_PLACE.into());
            }
            set.push(place);
        }
        let moved = match change {
            Edit::InsertParagraph { like, .. } => like.is_some(),
            Edit::InsertRows { block, like, .. } => {
                let same_table = changes
                    .iter()
                    .filter(
                        |other| matches!(other, Edit::InsertRows { block: b, .. } if b == block),
                    )
                    .count();
                like.is_some() && same_table > 1
            }
            _ => false,
        };
        if moved {
            return Err(BAD_CHANGES.into());
        }
    }
    Ok(())
}

/// The order to apply in, so that every number still means what it did when
/// the document was read: changes that move nothing first (replacements before
/// rewrites), then insertions from the end of the document towards its start.
fn in_order(changes: &[Edit]) -> Vec<(usize, &Edit)> {
    let mut ordered: Vec<(usize, &Edit)> = (1..).zip(changes).collect();
    ordered.sort_by_key(|&(number, change)| match change {
        Edit::ReplaceText { .. } => (0, Reverse((0, 0, usize::MAX - number))),
        Edit::InsertRows { block, after, .. } => (2, Reverse((*block, *after, number))),
        Edit::InsertParagraph { after, .. } | Edit::InsertTable { after, .. } => {
            (3, Reverse((*after, 0, number)))
        }
        _ => (1, Reverse((0, 0, usize::MAX - number))),
    });
    ordered
}

fn describe_change(change: &Edit) -> String {
    match change {
        Edit::ReplaceText { find, replace } if replace.is_empty() => {
            format!("Silinecek metin: \"{}\"", one_line(find))
        }
        Edit::ReplaceText { find, replace } => format!(
            "\"{}\" yerine \"{}\" yazılacak.",
            one_line(find),
            one_line(replace)
        ),
        Edit::SetParagraph { block, text } => {
            format!("{block}. paragrafın yeni metni: \"{}\"", plain(text))
        }
        Edit::InsertParagraph {
            after,
            text,
            like,
            align,
        } => {
            let mut line = format!(
                "{after}. bloktan sonra yeni paragraf{} eklenecek: \"{}\"",
                aligned(*align),
                plain(text)
            );
            if let Some(like) = like {
                line.push_str(&format!(" (biçim {like}. bloktan)"));
            }
            line
        }
        Edit::SetCell {
            block,
            row,
            column,
            text,
        } => format!(
            "{block}. tabloda {row}. satır {column}. sütun: \"{}\"",
            plain(text)
        ),
        Edit::InsertRows {
            block,
            after,
            rows,
            like,
        } => {
            let place = match *after {
                0 => "ilk satırdan önce".to_owned(),
                after => format!("{after}. satırdan sonra"),
            };
            let mut lines = vec![format!(
                "{block}. tabloda {place} {} yeni satır eklenecek.",
                rows.len()
            )];
            if let Some(like) = like {
                lines.push(format!("Biçim {like}. satırdan alınacak."));
            }
            for row in rows {
                let cells: Vec<String> = row.iter().map(plain).collect();
                lines.push(format!("[Yeni satır] {}", cells.join(" | ")));
            }
            lines.join("\n")
        }
        Edit::InsertTable { after, table } => {
            let place = match *after {
                0 => "Belgenin başına".to_owned(),
                after => format!("{after}. bloktan sonra"),
            };
            let mut lines = vec![format!("{place} yeni tablo eklenecek.")];
            describe_table(table, &mut lines);
            lines.join("\n")
        }
    }
}

fn describe_edit(
    arguments: &Value,
    exists: bool,
    files: &mut dyn OfficeFiles,
) -> Result<String, Failure> {
    if !exists {
        return Err(NO_FILE.into());
    }
    let changes = edits_of(arguments)?;
    let path = one_line(text(arguments, "path")?);
    // Only a paragraph or cell change needs the file: its runs may differ in look.
    let original = if changes
        .iter()
        .any(|change| matches!(change, Edit::SetParagraph { .. } | Edit::SetCell { .. }))
    {
        Some(read_file(arguments, files)?)
    } else {
        None
    };
    let loses_looks = |change: &Edit| match &original {
        Some(bytes) => write::loses_looks(bytes, change).map_err(failure),
        None => Ok(false),
    };
    let mut lines = vec![format!("Var olan belge değiştirilecek: {path}")];
    if let [change] = changes.as_slice() {
        lines.push(describe_change(change));
        if loses_looks(change)? {
            lines.push(write::LOOKS_LOST.to_owned());
        }
    } else {
        lines.push(format!(
            "{} değişiklik birlikte uygulanacak; biri yapılamazsa hiçbiri yapılmaz. \
             Numaralar belgenin şimdiki haline göredir.",
            changes.len()
        ));
        for (number, change) in (1..).zip(&changes) {
            lines.push(format!("Değişiklik {number}: {}", describe_change(change)));
            if loses_looks(change)? {
                lines.push(write::LOOKS_LOST.to_owned());
            }
        }
    }
    Ok(lines.join("\n"))
}

fn edit(arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
    let changes = edits_of(arguments)?;
    let original = read_file(arguments, files)?;
    let mut bytes = original.clone();
    let mut notes: Vec<String> = Vec::new();
    for (number, change) in in_order(&changes) {
        let explained = |error: WordError| {
            if changes.len() == 1 {
                failure(error)
            } else {
                Failure(format!(
                    "{number}. değişiklik yapılamadı, belge aynen kaldı: {error}"
                ))
            }
        };
        // A rewrite would undo what a replacement just did in the same place.
        if changes.len() > 1
            && write::target_source(&original, change).map_err(explained)?
                != write::target_source(&bytes, change).map_err(explained)?
        {
            return Err(SAME_PLACE.into());
        }
        let edited = write::edit_described(&bytes, change).map_err(explained)?;
        bytes = edited.bytes;
        notes.extend(edited.note.filter(|note| !notes.contains(note)));
    }
    files.write(text(arguments, "path")?, &bytes)?;
    let mut done = "Değişiklik kaydedildi; belgenin kalanı aynı kaldı.".to_owned();
    for note in notes {
        done.push('\n');
        done.push_str(&note);
    }
    Ok(done)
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

fn rows() -> Value {
    json!({ "type": "array", "items": { "type": "array", "items": {
        "description": "Metin ya da {\"text\",\"align\"}."
    } } })
}

fn alignment() -> Value {
    json!({ "enum": ["left", "center", "right", "justify"] })
}

fn table_properties() -> Value {
    json!({
        "rows": rows(),
        "header": { "type": "boolean", "description": "İlk satır başlık." },
        "borders": { "type": "boolean", "description": "false: çizgisiz (imza bloğu)." },
        "column_widths": { "type": "array", "items": { "type": "integer" }, "description": "Oran, 1-1000." },
        "column_align": { "type": "array", "items": alignment() }
    })
}

pub(super) fn tools() -> Vec<Box<dyn OfficeTool>> {
    vec![
        Box::new(Tool {
            name: "word_read",
            description: "Word (.docx) belgesini okur. Her paragraf ve tablo [numara] ile başlar.",
            properties: || json!({ "start": { "type": "integer", "description": "Devam için karakter konumu." } }),
            required: &[],
            summary: |_, _, _| Ok(String::new()),
            call: read_document,
        }),
        Box::new(Tool {
            name: "word_create",
            description: "Yeni Word belgesi (.docx) oluşturur: resmi yazı, tutanak, dilekçe. Var olan dosyanın yerine yalnız replace: true ile yazar.",
            properties: || {
                let mut block = json!({
                    "type": { "enum": ["heading", "paragraph", "list", "table", "page_break"] },
                    "text": text_or_runs(),
                    "level": { "type": "integer", "description": "heading: 1-6." },
                    "align": alignment(),
                    "first_line_indent_cm": { "type": "number", "description": "paragraph; resmi yazıda 1.25." },
                    "items": { "type": "array", "items": text_or_runs() },
                    "numbered": { "type": "boolean" }
                });
                if let (Some(block), Value::Object(table)) =
                    (block.as_object_mut(), table_properties())
                {
                    block.extend(table);
                }
                json!({
                    "blocks": {
                        "type": "array",
                        "items": { "type": "object", "properties": block, "required": ["type"] }
                    },
                    "margin_cm": { "type": "number", "description": "0.5-5; varsayılan 2.5." },
                    "paragraph_spacing_pt": { "type": "number", "description": "0-72; varsayılan 6." },
                    "line_spacing": { "type": "number", "description": "0.8-3; varsayılan 1." },
                    "page_numbers": { "type": "object", "description": "{\"total\": true (1/3), \"align\": \"right\"}" },
                    "replace": { "type": "boolean" }
                })
            },
            required: &["blocks"],
            summary: describe_new,
            call: create,
        }),
        Box::new(Tool {
            name: "word_edit",
            description: "Var olan Word belgesini değiştirir; kalanı korunur. Birden çok değişikliği changes ile tek çağrıda ver. Numaralar word_read'deki [numara]lardır. Metin değiştirmek için replace_text kullan.",
            properties: || {
                json!({
                    "action": { "enum": ["replace_text", "set_paragraph", "insert_paragraph", "set_cell", "insert_rows", "insert_table"] },
                    "find": { "type": "string", "description": "Belgede bir kez geçen metin." },
                    "replace": { "type": "string" },
                    "text": text_or_runs(),
                    "block": { "type": "integer" },
                    "after": { "type": "integer", "description": "0 en başa ekler. insert_rows: satır no." },
                    "row": { "type": "integer" },
                    "column": { "type": "integer" },
                    "rows": rows(),
                    "like": { "type": "integer", "description": "Biçimi alınacak paragraf; insert_rows: satır." },
                    "align": alignment(),
                    "table": { "type": "object", "description": "word_create'teki tablo alanları: rows, header, borders, column_widths, column_align." },
                    "changes": { "type": "array", "items": { "type": "object" }, "description": "Her biri action ve alanlarıyla; numaralar belgenin şimdiki haline göre." }
                })
            },
            required: &[],
            summary: describe_edit,
            call: edit,
        }),
    ]
}
