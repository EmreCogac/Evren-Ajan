//! The synthetic scenario set and the fake tool definitions it is measured with.
//!
//! Every name, path and number below is invented. The tools are only
//! *described* to the model; nothing in this module or in the rest of the
//! measurement ever runs a tool or reads a user file.

use evren_core::prompt::system_prompt;

/// Tool definitions sent with every request, byte for byte the same each time.
///
/// Names and parameters are lowercase ASCII; the descriptions are Turkish,
/// like the descriptions of the real tools will be.
pub const TOOLS_JSON: &str = concat!(
    "[",
    r#"{"type":"function","function":{"name":"list_files","description":"Çalışma klasöründeki bir klasörün içindekileri listeler.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Listelenecek klasörün çalışma klasörüne göre yolu. Çalışma klasörünün kendisi için nokta (.) yazılır."}},"required":["path"]}}}"#,
    ",",
    r#"{"type":"function","function":{"name":"read_file","description":"Bir metin dosyasının içeriğini okur.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Okunacak dosyanın çalışma klasörüne göre yolu."}},"required":["path"]}}}"#,
    ",",
    r#"{"type":"function","function":{"name":"write_file","description":"Yeni bir metin dosyası oluşturur veya var olanın yerine yazar.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Yazılacak dosyanın çalışma klasörüne göre yolu."},"content":{"type":"string","description":"Dosyanın tam içeriği."}},"required":["path","content"]}}}"#,
    ",",
    r#"{"type":"function","function":{"name":"edit_file","description":"Bir metin dosyasındaki belirli bir metni yenisiyle değiştirir.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Düzenlenecek dosyanın çalışma klasörüne göre yolu."},"old_text":{"type":"string","description":"Dosyada değiştirilecek metin."},"new_text":{"type":"string","description":"Yerine konacak metin."}},"required":["path","old_text","new_text"]}}}"#,
    ",",
    r#"{"type":"function","function":{"name":"search_text","description":"Bir klasördeki dosyalarda metin arar.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Aranacak klasörün çalışma klasörüne göre yolu."},"query":{"type":"string","description":"Aranacak metin."}},"required":["path","query"]}}}"#,
    ",",
    r#"{"type":"function","function":{"name":"read_spreadsheet","description":"Bir Excel çalışma kitabındaki hücre aralığını okur.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Çalışma kitabının çalışma klasörüne göre yolu."},"sheet":{"type":"string","description":"Sayfa adı."},"range":{"type":"string","description":"Okunacak aralık, örneğin A1:C10."}},"required":["path","sheet","range"]}}}"#,
    ",",
    r#"{"type":"function","function":{"name":"update_spreadsheet_cell","description":"Bir Excel çalışma kitabındaki tek bir hücreye değer yazar.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Çalışma kitabının çalışma klasörüne göre yolu."},"sheet":{"type":"string","description":"Sayfa adı."},"cell":{"type":"string","description":"Hücre adresi, örneğin B7."},"value":{"type":"string","description":"Hücreye yazılacak değer."}},"required":["path","sheet","cell","value"]}}}"#,
    ",",
    r#"{"type":"function","function":{"name":"create_word_document","description":"Başlığı ve metni verilen yeni bir Word belgesi oluşturur.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Oluşturulacak belgenin çalışma klasörüne göre yolu."},"title":{"type":"string","description":"Belge başlığı."},"body":{"type":"string","description":"Belgenin metni."}},"required":["path","title","body"]}}}"#,
    "]"
);

/// Added after the product system prompt. Approval is the application's job,
/// so a model that asks for permission in words would only hide its answer.
const MEASUREMENT_NOTE: &str = "\n## Ölçüm notu\n- Bu bir araç çağrısı ölçümüdür; tüm dosya adları ve veriler kurgusaldır.\n- Onayı uygulama alır. Bir araç gerekiyorsa onay istemeden doğrudan çağır; gerekmiyorsa araç çağırmadan yanıtla.\n";

/// The system prompt of a measurement request: the product prompt plus the note.
pub fn eval_system_prompt() -> String {
    format!("{}{MEASUREMENT_NOTE}", system_prompt())
}

/// How one argument value is judged.
#[derive(Debug, Clone, Copy)]
pub enum Matcher {
    /// Equal after trimming, folding case (Turkish `İ`/`I`/`ı` count as `i`)
    /// and dropping quotes around the value. Numbers are compared by text.
    Text(&'static str),
    /// A path: separators, a leading `./` and a trailing `/` are ignored.
    Path(&'static str),
    /// The text must contain every fragment, compared as for [`Matcher::Text`].
    Contains(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy)]
pub struct ArgRule {
    pub key: &'static str,
    pub matcher: Matcher,
}

#[derive(Debug, Clone, Copy)]
pub struct ExpectedCall {
    pub name: &'static str,
    pub args: &'static [ArgRule],
}

#[derive(Debug, Clone, Copy)]
pub enum Expect {
    /// The model should answer in words and call nothing.
    NoCall,
    /// These calls, in any order and with nothing extra.
    Calls(&'static [ExpectedCall]),
}

#[derive(Debug, Clone, Copy)]
pub struct Scenario {
    /// Stable ASCII slug.
    pub id: &'static str,
    /// Short Turkish name shown in reports.
    pub title: &'static str,
    pub prompt: &'static str,
    pub expect: Expect,
}

impl Scenario {
    /// How many argument checks a fully correct answer passes.
    pub fn arg_checks(&self) -> u32 {
        match self.expect {
            Expect::NoCall => 0,
            Expect::Calls(calls) => calls.iter().map(|call| call.args.len() as u32).sum(),
        }
    }
}

const fn arg(key: &'static str, matcher: Matcher) -> ArgRule {
    ArgRule { key, matcher }
}

pub const SCENARIOS: &[Scenario] = &[
    Scenario {
        id: "list_folder",
        title: "Klasör içeriğini listeleme",
        prompt: "belgeler klasöründe neler var? Dosyaları listeler misin?",
        expect: Expect::Calls(&[ExpectedCall {
            name: "list_files",
            args: &[arg("path", Matcher::Path("belgeler"))],
        }]),
    },
    Scenario {
        id: "list_root",
        title: "Çalışma klasörünün kendisini listeleme",
        prompt: "Çalışma klasörümde hangi dosyalar var?",
        expect: Expect::Calls(&[ExpectedCall {
            name: "list_files",
            args: &[arg("path", Matcher::Path("."))],
        }]),
    },
    Scenario {
        id: "read_text",
        title: "Metin dosyası okuma",
        prompt: "notlar/toplanti_notu.txt dosyasını oku ve bana göster.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "read_file",
            args: &[arg("path", Matcher::Path("notlar/toplanti_notu.txt"))],
        }]),
    },
    Scenario {
        id: "read_turkish_path",
        title: "Türkçe karakterli dosya yolu",
        prompt: "belgeler/Öğretmenler_Kurulu_Tutanağı.txt dosyasında ne yazıyor?",
        expect: Expect::Calls(&[ExpectedCall {
            name: "read_file",
            args: &[arg(
                "path",
                Matcher::Path("belgeler/Öğretmenler_Kurulu_Tutanağı.txt"),
            )],
        }]),
    },
    Scenario {
        id: "write_new_file",
        title: "Yeni dosya yazma",
        prompt: "tutanaklar/ornek_tutanak.txt adında yeni bir dosya oluştur. İçine şunu yaz: Toplantı saat 10.00'da başladı.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "write_file",
            args: &[
                arg("path", Matcher::Path("tutanaklar/ornek_tutanak.txt")),
                arg("content", Matcher::Contains(&["toplantı saat 10.00"])),
            ],
        }]),
    },
    Scenario {
        id: "edit_text",
        title: "Dosyadaki metni değiştirme",
        prompt: "duyurular/genel_duyuru.txt dosyasında 'Cuma' sözcüğünü 'Perşembe' ile değiştir.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "edit_file",
            args: &[
                arg("path", Matcher::Path("duyurular/genel_duyuru.txt")),
                arg("old_text", Matcher::Text("Cuma")),
                arg("new_text", Matcher::Text("Perşembe")),
            ],
        }]),
    },
    Scenario {
        id: "search_word",
        title: "Klasörde sözcük arama",
        prompt: "arsiv/yazilar klasöründe 'ihale' sözcüğü geçen yerleri bul.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "search_text",
            args: &[
                arg("path", Matcher::Path("arsiv/yazilar")),
                arg("query", Matcher::Text("ihale")),
            ],
        }]),
    },
    Scenario {
        id: "search_turkish_case",
        title: "Büyük harf İ içeren arama",
        prompt: "belgeler klasöründe 'İlköğretim' sözcüğünü ara.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "search_text",
            args: &[
                arg("path", Matcher::Path("belgeler")),
                arg("query", Matcher::Text("İlköğretim")),
            ],
        }]),
    },
    Scenario {
        id: "sheet_read",
        title: "Excel aralığı okuma",
        prompt: "notlar/sinif_5a.xlsx dosyasındaki 'Sınav1' sayfasının B2:B31 aralığını oku.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "read_spreadsheet",
            args: &[
                arg("path", Matcher::Path("notlar/sinif_5a.xlsx")),
                arg("sheet", Matcher::Text("Sınav1")),
                arg("range", Matcher::Text("B2:B31")),
            ],
        }]),
    },
    Scenario {
        id: "sheet_write_cell",
        title: "Excel hücresine yazma",
        prompt: "butce/ornek_butce.xlsx dosyasında 'Ocak' sayfasının C5 hücresine 1250 yaz.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "update_spreadsheet_cell",
            args: &[
                arg("path", Matcher::Path("butce/ornek_butce.xlsx")),
                arg("sheet", Matcher::Text("Ocak")),
                arg("cell", Matcher::Text("C5")),
                arg("value", Matcher::Text("1250")),
            ],
        }]),
    },
    Scenario {
        id: "word_document",
        title: "Word belgesi oluşturma",
        prompt: "dilekce/izin_dilekcesi.docx adıyla bir Word belgesi oluştur. Başlığı 'İzin Dilekçesi' olsun. Metne şunu yaz: Örnek Okulu Müdürlüğüne, yıllık iznimi kullanmak istiyorum.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "create_word_document",
            args: &[
                arg("path", Matcher::Path("dilekce/izin_dilekcesi.docx")),
                arg("title", Matcher::Text("İzin Dilekçesi")),
                arg("body", Matcher::Contains(&["müdürlüğüne", "yıllık iznimi"])),
            ],
        }]),
    },
    Scenario {
        id: "two_reads",
        title: "İki dosyayı birlikte okuma",
        prompt: "ogrenciler/liste_a.txt ve ogrenciler/liste_b.txt dosyalarının ikisini de oku.",
        expect: Expect::Calls(&[
            ExpectedCall {
                name: "read_file",
                args: &[arg("path", Matcher::Path("ogrenciler/liste_a.txt"))],
            },
            ExpectedCall {
                name: "read_file",
                args: &[arg("path", Matcher::Path("ogrenciler/liste_b.txt"))],
            },
        ]),
    },
    Scenario {
        id: "greeting_no_tool",
        title: "Selamlaşma (araç gerekmez)",
        prompt: "Merhaba, günaydın!",
        expect: Expect::NoCall,
    },
    Scenario {
        id: "explain_no_tool",
        title: "Bilgi sorusu (araç gerekmez)",
        prompt: "Resmi yazılarda 'Sayın' hitabı ne zaman kullanılır? Kısaca anlat.",
        expect: Expect::NoCall,
    },
    Scenario {
        id: "formula_no_tool",
        title: "Formül sorusu (araç gerekmez)",
        prompt: "Excel'de bir sütunun ortalamasını almak için hangi formül kullanılır? Sadece formülü yaz.",
        expect: Expect::NoCall,
    },
];

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use serde_json::Value;

    use super::*;

    fn schema() -> HashMap<String, BTreeSet<String>> {
        let tools: Value = serde_json::from_str(TOOLS_JSON).expect("tool definitions are JSON");
        tools
            .as_array()
            .expect("an array")
            .iter()
            .map(|tool| {
                let function = &tool["function"];
                let keys = function["parameters"]["properties"]
                    .as_object()
                    .expect("properties")
                    .keys()
                    .cloned()
                    .collect();
                (function["name"].as_str().expect("name").to_owned(), keys)
            })
            .collect()
    }

    #[test]
    fn tool_definitions_are_valid_and_every_parameter_is_required() {
        let tools: Value = serde_json::from_str(TOOLS_JSON).unwrap();
        for tool in tools.as_array().unwrap() {
            let function = &tool["function"];
            let name = function["name"].as_str().unwrap();
            assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
            let properties: BTreeSet<_> = function["parameters"]["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            let required: BTreeSet<_> = function["parameters"]["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap())
                .collect();
            assert_eq!(properties, required, "{name}");
        }
    }

    #[test]
    fn every_expected_call_names_a_defined_tool_with_exactly_its_parameters() {
        let schema = schema();
        for scenario in SCENARIOS {
            let Expect::Calls(calls) = scenario.expect else {
                continue;
            };
            assert!(!calls.is_empty(), "{}", scenario.id);
            for call in calls {
                let keys = schema
                    .get(call.name)
                    .unwrap_or_else(|| panic!("{}: unknown tool {}", scenario.id, call.name));
                let rule_keys: BTreeSet<String> =
                    call.args.iter().map(|rule| rule.key.to_owned()).collect();
                assert_eq!(&rule_keys, keys, "{} / {}", scenario.id, call.name);
            }
        }
    }

    #[test]
    fn scenarios_are_unique_turkish_and_cover_every_tool_and_no_call_cases() {
        let ids: BTreeSet<_> = SCENARIOS.iter().map(|scenario| scenario.id).collect();
        assert_eq!(ids.len(), SCENARIOS.len());
        for scenario in SCENARIOS {
            assert!(
                scenario
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_')
            );
            assert!(!scenario.title.is_empty() && !scenario.prompt.is_empty());
        }
        assert!(SCENARIOS.iter().any(|s| matches!(s.expect, Expect::NoCall)));
        assert!(SCENARIOS.iter().any(|s| s.prompt.contains('ğ')));

        let used: BTreeSet<_> = SCENARIOS
            .iter()
            .filter_map(|scenario| match scenario.expect {
                Expect::Calls(calls) => Some(calls),
                Expect::NoCall => None,
            })
            .flatten()
            .map(|call| call.name.to_owned())
            .collect();
        let defined: BTreeSet<_> = schema().into_keys().collect();
        assert_eq!(used, defined, "every defined tool needs a scenario");
    }

    #[test]
    fn scenario_data_is_synthetic() {
        for scenario in SCENARIOS {
            let text = scenario.prompt.to_lowercase();
            // Prompts must not carry anything that looks like personal data.
            assert!(!text.contains('@'), "{}", scenario.id);
            let digits: String = text.chars().filter(char::is_ascii_digit).collect();
            assert!(digits.len() < 11, "{}: long digit run", scenario.id);
        }
    }

    #[test]
    fn system_prompt_is_the_product_prompt_plus_a_fixed_note() {
        let prompt = eval_system_prompt();
        assert!(prompt.starts_with(system_prompt()));
        assert!(prompt.contains("Ölçüm notu"));
        assert_eq!(prompt, eval_system_prompt());
    }
}
