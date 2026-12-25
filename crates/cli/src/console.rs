//! What the commands need from the terminal, so tests can script it.

use std::io::{self, BufRead, Write};

use evren_core::text::is_hidden;

pub trait Console: Send + Sync {
    /// Prints text as it is, without adding a line break.
    fn show(&self, text: &str);

    /// Asks for one line. `None` when input ended or could not be read.
    fn ask(&self, prompt: &str) -> Option<String>;

    /// Like [`Console::ask`], without showing what is typed.
    fn ask_secret(&self, prompt: &str) -> Option<String>;

    fn say(&self, text: &str) {
        self.show(text);
        self.show("\n");
    }
}

pub struct Terminal;

impl Console for Terminal {
    fn show(&self, text: &str) {
        let mut out = io::stdout().lock();
        // A closed output is not worth failing the command for.
        let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    }

    fn ask(&self, prompt: &str) -> Option<String> {
        self.show(prompt);
        let mut line = String::new();
        match io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim().to_owned()),
        }
    }

    fn ask_secret(&self, prompt: &str) -> Option<String> {
        rpassword::prompt_password(prompt)
            .ok()
            .map(|line| line.trim().to_owned())
    }
}

/// Spells out characters that could move the cursor, recolour the terminal,
/// reorder or hide text, in anything that did not come from this program, so
/// the user sees what is really there.
pub fn printable(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        if is_hidden(c) {
            shown.push_str(&format!("<U+{:04X}>", u32::from(c)));
        } else {
            shown.push(c);
        }
    }
    shown
}

#[cfg(test)]
pub(crate) mod testing {
    use std::{collections::VecDeque, sync::Mutex};

    use super::*;

    /// Answers from a prepared list and records everything shown.
    #[derive(Default)]
    pub(crate) struct Script {
        answers: Mutex<VecDeque<String>>,
        shown: Mutex<String>,
    }

    impl Script {
        pub(crate) fn new(answers: &[&str]) -> Self {
            Self {
                answers: Mutex::new(answers.iter().map(|&a| a.to_owned()).collect()),
                shown: Mutex::default(),
            }
        }

        pub(crate) fn shown(&self) -> String {
            self.shown.lock().unwrap().clone()
        }
    }

    impl Console for Script {
        fn show(&self, text: &str) {
            self.shown.lock().unwrap().push_str(text);
        }

        fn ask(&self, prompt: &str) -> Option<String> {
            self.show(prompt);
            self.answers.lock().unwrap().pop_front()
        }

        fn ask_secret(&self, prompt: &str) -> Option<String> {
            self.ask(prompt)
        }
    }

    #[test]
    fn terminal_control_characters_are_removed() {
        assert_eq!(
            printable("a\u{1b}[2J\u{202e}b\r\nc\td"),
            "a<U+001B>[2J<U+202E>b\nc\td"
        );
        assert_eq!(
            printable("x\ry\u{200B}\u{200F}\u{061C}"),
            "x<U+000D>y<U+200B><U+200F><U+061C>"
        );
        assert_eq!(
            printable("a\u{FE0F}\u{E0100}\u{E0041}"),
            "a<U+FE0F><U+E0100><U+E0041>"
        );
        let turkish = "Çağrı İşçi: öğüt, şüphe.\n\tSatır";
        assert_eq!(printable(turkish), turkish);
    }
}
