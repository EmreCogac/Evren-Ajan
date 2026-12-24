//! The synthetic scenario set. Every name, path and number is invented.
//!
//! Only the tools the agent really has are measured, so a new tool needs a new
//! scenario here (a test enforces it).

/// How one argument value is judged.
#[derive(Debug, Clone, Copy)]
pub enum Matcher {
    /// Equal after trimming, folding case (Turkish `İ`/`I`/`ı` count as `i`)
    /// and dropping quotes around the value.
    Text(&'static str),
    /// A path: separators, a leading `./` and a trailing `/` are ignored. An
    /// expected `.` also accepts a call that leaves the argument out.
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
    /// Arguments the tool accepts that do not change whether the call is right.
    pub optional: &'static [&'static str],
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

/// `read_file` can read a part of a long file.
const OPTIONAL_READ: &[&str] = &["offset", "limit"];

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
            optional: &[],
        }]),
    },
    Scenario {
        id: "list_root",
        title: "Çalışma klasörünün kendisini listeleme",
        prompt: "Çalışma klasörümde hangi dosyalar var?",
        expect: Expect::Calls(&[ExpectedCall {
            name: "list_files",
            args: &[arg("path", Matcher::Path("."))],
            optional: &[],
        }]),
    },
    Scenario {
        id: "read_text",
        title: "Metin dosyası okuma",
        prompt: "notlar/toplanti_notu.txt dosyasını oku ve bana göster.",
        expect: Expect::Calls(&[ExpectedCall {
            name: "read_file",
            args: &[arg("path", Matcher::Path("notlar/toplanti_notu.txt"))],
            optional: OPTIONAL_READ,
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
            optional: OPTIONAL_READ,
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
            optional: &[],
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
            optional: &[],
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
                optional: OPTIONAL_READ,
            },
            ExpectedCall {
                name: "read_file",
                args: &[arg("path", Matcher::Path("ogrenciler/liste_b.txt"))],
                optional: OPTIONAL_READ,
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
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn scenarios_are_unique_and_include_no_call_cases() {
        let ids: BTreeSet<_> = SCENARIOS.iter().map(|scenario| scenario.id).collect();
        assert_eq!(ids.len(), SCENARIOS.len());
        assert!(SCENARIOS.iter().any(|s| matches!(s.expect, Expect::NoCall)));
        assert!(SCENARIOS.iter().any(|s| s.prompt.contains('ğ')));
    }

    #[test]
    fn scenario_data_is_synthetic() {
        for scenario in SCENARIOS {
            // Nothing that looks like an address or an identity number.
            assert!(!scenario.prompt.contains('@'), "{}", scenario.id);
            let digits = scenario.prompt.chars().filter(char::is_ascii_digit);
            assert!(digits.count() < 11, "{}", scenario.id);
        }
    }
}
