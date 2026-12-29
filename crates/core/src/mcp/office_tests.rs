//! The shipped office tools on real files, through the registry.

use std::{fs, sync::Mutex, time::Duration};

use evren_mcp_office::{excel, word};
use evren_policy::approval::{
    ApprovalLevel, ApprovalRequest, ApprovalUnavailable, Approver, UserDecision,
};
use serde_json::{Value, json};

use super::{tests::ONE_AT_A_TIME, *};
use crate::{registry::ToolRegistry, tools::testing::Sandbox};

const XLSX: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/sinif-listesi.xlsx");
const ODS: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/sinif-listesi.ods");
const DOCX: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/tutanak.docx");
const SCAN: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/tarama.pdf");
const SHEET: &str = "9-A Notları";

struct Seen {
    level: ApprovalLevel,
    details: String,
}

struct Person {
    answer: UserDecision,
    seen: Mutex<Vec<Seen>>,
    /// Runs while the question is on screen.
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Person {
    fn new(answer: UserDecision) -> Self {
        Self {
            answer,
            seen: Mutex::default(),
            meanwhile: Mutex::default(),
        }
    }

    fn yes() -> Self {
        Self::new(UserDecision::Approved)
    }

    fn details(&self) -> String {
        self.seen
            .lock()
            .unwrap()
            .last()
            .map(|seen| seen.details.clone())
            .unwrap_or_default()
    }

    fn asked(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl Approver for Person {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        self.seen.lock().unwrap().push(Seen {
            level: request.level,
            details: request.details.unwrap_or_default().to_owned(),
        });
        if let Some(meanwhile) = self.meanwhile.lock().unwrap().take() {
            meanwhile();
        }
        Ok(Some(self.answer))
    }
}

struct Office {
    writes: WriteContext,
    registry: ToolRegistry,
    // Dropped last: the folder cannot be removed while a tool holds it open.
    sandbox: Sandbox,
}

fn office() -> Office {
    let sandbox = Sandbox::new();
    sandbox.write("liste.xlsx", XLSX);
    sandbox.write("liste.ods", ODS);
    sandbox.write("tutanak.docx", DOCX);
    sandbox.write("tarama.pdf", SCAN);
    let writes = WriteContext::new(sandbox.context.clone());
    let mut registry = ToolRegistry::new();
    for tool in builtin_tools(writes.clone()).unwrap() {
        registry.register(tool).unwrap();
    }
    Office {
        sandbox,
        writes,
        registry,
    }
}

impl Office {
    async fn call(
        &self,
        name: &str,
        arguments: Value,
        person: &Person,
    ) -> Result<String, ToolError> {
        let target = self.registry.get(name)?.target(&arguments)?;
        self.registry
            .execute(name, &arguments, &target, person, Duration::from_secs(10))
            .await
            .map(|output| output.content().to_owned())
    }

    fn read(&self, path: &str) -> Vec<u8> {
        fs::read(self.sandbox.path(path)).unwrap()
    }
}

fn averages(path: &str) -> Value {
    json!({
        "path": path,
        "sheet": SHEET,
        "header_row": 2,
        "header": "Ortalama 2",
        "values": (3..=7).map(|row| format!("=AVERAGE(C{row}:D{row})")).collect::<Vec<_>>(),
    })
}

#[tokio::test]
async fn the_class_average_scenario_works_in_both_formats() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    for (path, original) in [("liste.xlsx", XLSX), ("liste.ods", ODS)] {
        let person = Person::yes();
        let list = office
            .call("table_read", json!({ "path": path }), &person)
            .await
            .unwrap();
        assert!(
            list.contains(SHEET) && list.contains("Deneme Çağlar"),
            "{list}"
        );
        assert_eq!(person.asked(), 0, "reading asks nothing");

        let done = office
            .call("table_add_column", averages(path), &person)
            .await
            .unwrap();
        assert!(done.starts_with("Kaydedildi."), "{done}");
        let details = person.details();
        assert!(
            details.starts_with("Var olan dosya değiştirilecek:"),
            "{details}"
        );
        assert!(details.contains("Ortalama 2") && details.contains("7. satır: =AVERAGE(C7:D7)"));

        let after = office
            .call(
                "table_read",
                json!({ "path": path, "sheet": SHEET, "formulas": true }),
                &person,
            )
            .await
            .unwrap();
        assert!(
            after.contains("Ortalama 2") && after.contains("AVERAGE(C3:D3)"),
            "{after}"
        );

        assert_eq!(office.writes.undo(), Ok(Some(path.to_owned())));
        assert_eq!(office.read(path), original);
    }
    let log = office.sandbox.audit_text();
    assert!(log.contains("table_add_column") && log.contains("liste.ods"));
    assert!(!log.contains("AVERAGE") && !log.contains("Ortalama"));
}

#[tokio::test]
async fn denied_changes_leave_every_file_alone() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let no = Person::new(UserDecision::Denied);
    for (tool, arguments) in [
        ("table_add_column", averages("liste.xlsx")),
        (
            "table_write_cells",
            json!({ "path": "liste.ods", "sheet": SHEET, "cells": [{ "cell": "C3", "value": 1 }] }),
        ),
        (
            "table_delete_sheet",
            json!({ "path": "liste.xlsx", "sheet": "Yoklama" }),
        ),
        (
            "word_edit",
            json!({ "path": "tutanak.docx", "action": "replace_text", "find": "kasım", "replace": "aralık" }),
        ),
        (
            "word_create",
            json!({ "path": "yeni.docx", "blocks": [{ "type": "paragraph", "text": "x" }] }),
        ),
    ] {
        let result = office.call(tool, arguments, &no).await;
        assert!(
            matches!(result, Err(ToolError::NotApproved(_))),
            "{tool}: {result:?}"
        );
    }
    assert_eq!(office.read("liste.xlsx"), XLSX);
    assert_eq!(office.read("liste.ods"), ODS);
    assert_eq!(office.read("tutanak.docx"), DOCX);
    assert!(!office.sandbox.path("yeni.docx").exists());
    let levels: Vec<ApprovalLevel> = no.seen.lock().unwrap().iter().map(|s| s.level).collect();
    assert_eq!(levels[2], ApprovalLevel::Delete);
    assert_eq!(
        levels
            .iter()
            .filter(|l| **l == ApprovalLevel::Write)
            .count(),
        4
    );
}

#[tokio::test]
async fn a_long_class_list_is_offered_in_full() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let person = Person::yes();
    let cells: Vec<Value> = (0..40)
        .flat_map(|i| {
            let row = i + 10;
            [
                json!({ "cell": format!("A{row}"), "value": i + 1 }),
                json!({ "cell": format!("B{row}"), "value": format!("Deneme Öğrenci Numarası {i:02} Soyadı") }),
                json!({ "cell": format!("C{row}"), "value": "14.09.2026" }),
            ]
        })
        .collect();
    office
        .call(
            "table_write_cells",
            json!({ "path": "liste.xlsx", "sheet": SHEET, "cells": cells }),
            &person,
        )
        .await
        .unwrap();
    let details = person.details();
    assert!(details.len() > 2000, "{}", details.len());
    for i in 0..40 {
        assert!(details.contains(&format!("Numarası {i:02} Soyadı")));
    }
    assert!(details.contains("14.09.2026 (tarih)"));
    assert!(details.lines().count() >= 122);
}

#[tokio::test]
async fn text_that_looks_like_a_formula_stays_text_when_quoted() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let person = Person::yes();
    office
        .call(
            "table_write_cells",
            json!({ "path": "liste.xlsx", "sheet": SHEET, "cells": [
                { "cell": "K1", "value": "'=1+1" },
                { "cell": "K2", "value": "00123" },
                { "cell": "K3", "value": "a\nb\u{202e}" },
            ] }),
            &person,
        )
        .await
        .unwrap();
    let details = person.details();
    assert!(details.contains("K3 = \"a ⏎ b<U+202E>\""), "{details}");
    let read = excel::read::read_range(
        &office.read("liste.xlsx"),
        &excel::read::ReadRequest {
            sheet: Some(SHEET.to_owned()),
            range: Some("K1:K2".to_owned()),
            formulas: true,
        },
    )
    .unwrap();
    assert!(read.contains("=1+1") && read.contains("00123"), "{read}");
}

#[tokio::test]
async fn outside_references_are_refused_in_both_formats() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    for path in ["liste.xlsx", "liste.ods"] {
        let result = office
            .call(
                "table_write_cells",
                json!({ "path": path, "sheet": SHEET, "cells": [
                    { "cell": "K1", "value": "=INDIRECT(\"'file:///x'#$A1\")" }
                ] }),
                &Person::yes(),
            )
            .await
            .unwrap();
        assert!(result.starts_with("Hata: "), "{path}: {result}");
    }
    assert_eq!(office.read("liste.xlsx"), XLSX);
    assert_eq!(office.read("liste.ods"), ODS);
}

#[tokio::test]
async fn mistakes_are_explained_and_never_reach_the_user() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let person = Person::yes();
    let cases = [
        (
            "table_write_cells",
            json!({ "path": "liste.xlsx", "sheet": SHEET, "cell": "A1", "value": 1 }),
            "Tanınmayan bir argüman",
        ),
        (
            "table_write_cells",
            json!({ "path": "liste.xlsx", "sheet": SHEET, "cells": { "A1": 1 } }),
            "\"cells\" şöyle olmalı",
        ),
        (
            "table_add_column",
            json!({ "path": "liste.xlsx", "sheet": SHEET, "header": "x", "values": [] }),
            "header_row",
        ),
        (
            "table_format",
            json!({ "path": "liste.ods", "sheet": SHEET, "range": "A2", "bold": true }),
            "ODS",
        ),
        (
            "table_delete_sheet",
            json!({ "path": "yok.xlsx", "sheet": "x" }),
            "dosya yok",
        ),
        (
            "word_create",
            json!({ "path": "tutanak.docx", "blocks": [{ "type": "paragraph", "text": "x" }] }),
            "zaten var",
        ),
        (
            "word_create",
            json!({ "path": "a.txt", "blocks": [] }),
            ".docx",
        ),
        (
            "word_create",
            json!({ "path": "a.docx", "blocks": [{ "type": "title" }] }),
            "blocks",
        ),
        (
            "word_edit",
            json!({ "path": "tutanak.docx", "action": "set_cell", "block": 1 }),
            "action",
        ),
    ];
    for (tool, arguments, expected) in cases {
        let result = office.call(tool, arguments, &person).await.unwrap();
        assert!(
            result.starts_with("Hata: ") && result.contains(expected),
            "{tool}: {result}"
        );
    }
    assert_eq!(person.asked(), 0);
    assert_eq!(office.read("tutanak.docx"), DOCX);
}

#[tokio::test]
async fn a_wrong_sheet_name_is_told_to_the_model_and_changes_nothing() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let result = office
        .call(
            "table_rename_sheet",
            json!({ "path": "liste.xlsx", "sheet": "Olmayan", "name": "y" }),
            &Person::yes(),
        )
        .await
        .unwrap();
    assert!(result.contains("O adda bir sayfa yok"), "{result}");
    assert_eq!(office.read("liste.xlsx"), XLSX);
}

#[tokio::test]
async fn a_file_that_changes_while_the_user_reads_is_not_overwritten() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let person = Person::yes();
    let path = office.sandbox.path("liste.xlsx");
    let other = excel::write::apply(
        XLSX,
        &[excel::write::Change::AddSheet {
            name: "Kullanıcı".to_owned(),
        }],
    )
    .unwrap()
    .bytes;
    let theirs = other.clone();
    *person.meanwhile.lock().unwrap() = Some(Box::new(move || fs::write(path, theirs).unwrap()));

    let result = office
        .call("table_add_column", averages("liste.xlsx"), &person)
        .await
        .unwrap();

    assert!(
        result.contains("Onay beklenirken dosya değiştiği"),
        "{result}"
    );
    assert_eq!(office.read("liste.xlsx"), other);
}

#[tokio::test]
async fn word_documents_are_created_replaced_and_undone() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let person = Person::yes();
    let letter = json!({ "path": "yazi.docx", "blocks": [
        { "type": "heading", "level": 1, "text": "Dilekçe", "align": "center" },
        { "type": "paragraph", "text": "İzin talep ediyorum. ".repeat(200), "align": "justify" },
        { "type": "list", "numbered": true, "items": ["bir", "iki"] },
        { "type": "table", "rows": [["Ad", "Görev"], ["Deneme", "Öğretmen"]], "header": true },
    ] });
    office.call("word_create", letter, &person).await.unwrap();
    let details = person.details();
    assert!(details.starts_with("Yeni Word belgesi oluşturulacak: yazi.docx"));
    assert!(details.len() > 2000);
    for part in [
        "[Başlık 1, ortalı] Dilekçe",
        "[Liste] 2. iki",
        "[Tablo] Deneme | Öğretmen",
    ] {
        assert!(details.contains(part), "{part}: {details}");
    }
    assert_eq!(office.writes.undo(), Ok(Some("yazi.docx".to_owned())));
    assert!(!office.sandbox.path("yazi.docx").exists());

    let replaced = office
        .call(
            "word_create",
            json!({ "path": "tutanak.docx", "replace": true,
                    "blocks": [{ "type": "paragraph", "text": "yeni" }] }),
            &person,
        )
        .await
        .unwrap();
    assert!(
        person
            .details()
            .starts_with("DİKKAT: var olan tutanak.docx")
    );
    assert!(replaced.contains("/geri"), "{replaced}");
    office.writes.undo().unwrap();
    assert_eq!(office.read("tutanak.docx"), DOCX);

    office
        .call(
            "word_edit",
            json!({ "path": "tutanak.docx", "action": "replace_text",
                    "find": "kasım", "replace": "aralık" }),
            &person,
        )
        .await
        .unwrap();
    assert!(person.details().contains("\"kasım\" yerine \"aralık\""));
    let read = office
        .call("word_read", json!({ "path": "tutanak.docx" }), &person)
        .await
        .unwrap();
    assert!(read.contains("aralık") && !read.contains("kasım"), "{read}");
    office.writes.undo().unwrap();
    assert_eq!(office.read("tutanak.docx"), DOCX);
    assert!(word::read::read(DOCX, word::read::ReadOptions::default()).is_ok());
}

#[tokio::test]
async fn a_new_table_is_asked_for_in_full_never_replaces_silently_and_is_undone() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    for path in ["yeni.xlsx", "yeni.ods"] {
        let arguments = json!({ "path": path, "sheets": [{
            "name": "Liste",
            "header": ["Ad", "Telefon", "Ortalama"],
            "rows": [["Deneme Kişi", "05550000000", "=AVERAGE(1,2)"]],
        }] });
        let no = Person::new(UserDecision::Denied);
        let denied = office.call("table_create", arguments.clone(), &no).await;
        assert!(
            matches!(denied, Err(ToolError::NotApproved(_))),
            "{denied:?}"
        );
        assert!(!office.sandbox.path(path).exists());
        {
            let seen = no.seen.lock().unwrap();
            assert_eq!(seen[0].level, ApprovalLevel::Write);
            let details = &seen[0].details;
            assert!(details.contains("05550000000") && details.contains("AVERAGE"));
        }

        let person = Person::yes();
        office
            .call("table_create", arguments.clone(), &person)
            .await
            .unwrap();
        let written = office.read(path);
        let again = office.call("table_create", arguments, &person).await;
        assert!(
            matches!(&again, Ok(text) if text.contains("zaten var")) || again.is_err(),
            "{again:?}"
        );
        assert_eq!(person.asked(), 1, "a refusal is not asked about");
        assert_eq!(office.read(path), written);
        assert_eq!(office.writes.undo(), Ok(Some(path.to_owned())));
        assert!(!office.sandbox.path(path).exists());
    }
    let log = office.sandbox.audit_text();
    assert!(log.contains("table_create") && !log.contains("Deneme"));
}

#[cfg(windows)]
#[tokio::test]
async fn a_file_held_open_by_another_program_is_left_alone() {
    use std::os::windows::fs::OpenOptionsExt;

    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let person = Person::yes();
    let path = office.sandbox.path("liste.xlsx");
    let lock: std::sync::Arc<Mutex<Option<fs::File>>> = std::sync::Arc::default();
    let held = std::sync::Arc::clone(&lock);
    // Others may read it but not write or replace it, like an open workbook.
    *person.meanwhile.lock().unwrap() = Some(Box::new(move || {
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .unwrap();
        *held.lock().unwrap() = Some(file);
    }));

    let result = office
        .call("table_add_column", averages("liste.xlsx"), &person)
        .await
        .unwrap();

    assert!(result.starts_with("Hata: "), "{result}");
    assert!(result.contains("başka bir programda açık"), "{result}");
    drop(lock.lock().unwrap().take());
    assert_eq!(office.read("liste.xlsx"), XLSX);
}

#[tokio::test]
async fn scanned_pages_say_that_reading_them_needs_consent() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    let person = Person::yes();
    let text = office
        .call("pdf_read", json!({ "path": "tarama.pdf" }), &person)
        .await
        .unwrap();
    assert!(
        text.contains("taranmış görüntü") && text.contains("onay istenir"),
        "{text}"
    );
    assert_eq!(person.asked(), 0);
}

#[tokio::test]
async fn the_definitions_are_the_same_bytes_on_every_start() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let first = office().registry.definitions_json();
    let second = office().registry.definitions_json();
    assert_eq!(first, second);
    println!("office definitions: {} bytes", first.len());
    assert!(first.len() < 9 * 1024, "{}", first.len());
    let office = office();
    let registered: Vec<&str> = office.registry.names().collect();
    let mut listed: Vec<&str> = LEVELS.iter().map(|(name, _)| *name).collect();
    listed.sort_unstable();
    assert_eq!(registered, listed);
}

const MIXED: &str = "mixta.docx";

/// The text of a document, as the user would read it.
fn text_of(bytes: &[u8]) -> String {
    word::read::read(bytes, word::read::ReadOptions::default())
        .unwrap()
        .text
}

/// A call that must succeed: its text is returned.
async fn done(office: &Office, name: &str, arguments: Value, person: &Person) -> String {
    let result = office.call(name, arguments, person).await.unwrap();
    assert!(!result.starts_with("Hata: "), "{name}: {result}");
    result
}

/// A letter whose second paragraph and its table cell each hold runs with
/// different looks: "Bu " plain and a bold or italic word after it.
async fn mixed_letter(office: &Office) {
    let yes = Person::yes();
    done(
        office,
        "word_create",
        json!({ "path": MIXED, "blocks": [
            { "type": "paragraph", "text": "Bir" },
            { "type": "table", "rows": [["Ad", "Not"], ["Deneme", "90"]] },
        ] }),
        &yes,
    )
    .await;
    done(
        office,
        "word_edit",
        json!({ "path": MIXED, "action": "insert_paragraph", "after": 1,
            "text": [{ "text": "Bu " }, { "text": "kalın", "bold": true }] }),
        &yes,
    )
    .await;
    done(
        office,
        "word_edit",
        json!({ "path": MIXED, "action": "set_cell", "block": 3, "row": 2, "column": 1,
            "text": [{ "text": "Bu " }, { "text": "eğik", "italic": true }] }),
        &yes,
    )
    .await;
}

#[tokio::test]
async fn word_edit_offers_the_look_warning_and_applies_a_paragraph_after_yes() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    mixed_letter(&office).await;
    let yes = Person::yes();

    // The first paragraph has one look: nothing is said about it.
    done(
        &office,
        "word_edit",
        json!({ "path": MIXED, "action": "set_paragraph", "block": 1, "text": "Ilk" }),
        &yes,
    )
    .await;
    assert!(
        !yes.details().contains(word::write::LOOKS_LOST),
        "{}",
        yes.details()
    );

    // The paragraph with a bold word is offered with the sentence, and changed after yes.
    let result = done(
        &office,
        "word_edit",
        json!({ "path": MIXED, "action": "set_paragraph", "block": 2, "text": "Yeni metin" }),
        &yes,
    )
    .await;
    assert!(
        yes.details().contains(word::write::LOOKS_LOST),
        "{}",
        yes.details()
    );
    assert!(result.contains(word::write::LOOKS_LOST), "{result}");
    let text = text_of(&office.read(MIXED));
    assert!(text.contains("Yeni metin"), "{text}");
    assert!(!text.contains("kalın"), "{text}");
}

#[tokio::test]
async fn word_edit_offers_the_look_warning_for_a_cell_and_changes_nothing_after_no() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    mixed_letter(&office).await;
    let before = office.read(MIXED);
    let arguments = json!({ "path": MIXED, "action": "set_cell", "block": 3, "row": 2,
        "column": 1, "text": "Yeni" });

    let no = Person::new(UserDecision::Denied);
    let result = office.call("word_edit", arguments.clone(), &no).await;
    assert!(
        matches!(result, Err(ToolError::NotApproved(_))),
        "{result:?}"
    );
    assert!(
        no.details().contains(word::write::LOOKS_LOST),
        "{}",
        no.details()
    );
    assert_eq!(office.read(MIXED), before);

    let yes = Person::yes();
    done(&office, "word_edit", arguments, &yes).await;
    assert!(
        yes.details().contains(word::write::LOOKS_LOST),
        "{}",
        yes.details()
    );
    assert!(text_of(&office.read(MIXED)).contains("Yeni"));
}

#[tokio::test]
async fn a_look_warning_paragraph_that_changes_while_asked_is_not_overwritten() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let office = office();
    mixed_letter(&office).await;
    let person = Person::yes();
    let path = office.sandbox.path(MIXED);
    let theirs = DOCX.to_vec();
    let other = theirs.clone();
    *person.meanwhile.lock().unwrap() = Some(Box::new(move || fs::write(path, other).unwrap()));

    let result = office
        .call(
            "word_edit",
            json!({ "path": MIXED, "action": "set_paragraph", "block": 2, "text": "Yeni" }),
            &person,
        )
        .await
        .unwrap();

    assert!(
        person.details().contains(word::write::LOOKS_LOST),
        "{}",
        person.details()
    );
    assert!(
        result.contains("Onay beklenirken dosya değiştiği"),
        "{result}"
    );
    assert_eq!(office.read(MIXED), theirs);
}
