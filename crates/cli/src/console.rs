//! What the commands need from the terminal, so tests can script it.

use std::io::{self, BufRead, Write};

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

/// Removes characters that could move the cursor, recolour the terminal or
/// reorder text, from anything that did not come from this program.
pub fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| {
            matches!(c, '\n' | '\t')
                || !(c.is_control()
                    || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        })
        .collect()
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
        assert_eq!(printable("a\u{1b}[2J\u{202e}b\r\nc\td"), "a[2Jb\nc\td");
    }
}
