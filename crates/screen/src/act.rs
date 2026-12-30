//! One approved action on one element of an allowed window.
//!
//! Only accessibility patterns are used: nothing moves the mouse or types, and
//! no hook is installed. The child reads the window again, finds the element
//! the user approved, says `ready`, and acts only when the parent answers
//! `go`. The parent checks the switch, the list and the window again just
//! before that word, and kills the child when the call is dropped. So what
//! happens before `go` certainly did nothing; after it, a missing answer means
//! the action may or may not have happened, and it is never repeated.

use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::tree::{Element, MAX_NAME_CHARS, Role, Snapshot};

/// Characters of the text one action writes.
pub const MAX_WRITTEN_CHARS: usize = 4000;
/// Pixels the pointer may tremble without counting as moved.
const MOUSE_SLACK: i32 = 8;
/// The pointer has to be this still before an action begins: the hand that
/// approved it may still be moving.
const REST: Duration = Duration::from_millis(300);
/// A pointer that has not rested by then stops the action.
pub(crate) const REST_LIMIT: Duration = Duration::from_secs(2);
pub(crate) const READY: &str = "ready";
pub(crate) const GO: &str = "go";
const POLL: Duration = Duration::from_millis(20);
const MAX_ANSWER: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Action {
    Press,
    Tick,
    Untick,
    Choose,
    Write(String),
}

impl Action {
    /// Whether an element of this kind can be asked to do this.
    pub fn fits(&self, role: Role) -> bool {
        match self {
            Self::Press => matches!(role, Role::Button | Role::Link | Role::MenuItem),
            Self::Tick | Self::Untick => role == Role::CheckBox,
            Self::Choose => matches!(
                role,
                Role::RadioButton | Role::ListItem | Role::TabItem | Role::TreeItem
            ),
            Self::Write(_) => matches!(
                role,
                Role::Edit | Role::Document | Role::ComboBox | Role::Cell
            ),
        }
    }
}

/// An element as a reading showed it: what it is, what it is called and where
/// it was among the elements that can be acted on.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Described {
    pub role: Role,
    pub name: String,
    pub position: u32,
    pub depth: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActRequest {
    pub window: i64,
    pub process: u32,
    pub program: String,
    pub title: String,
    pub target: Described,
    pub action: Action,
    /// [`record_digest`] of the reading the question was based on.
    pub record: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActError {
    #[error("{}", self.message())]
    Off,
    #[error("{}", self.message())]
    Unavailable,
    #[error("{}", self.message())]
    NoSuchWindow,
    #[error("{}", self.message())]
    Changed,
    #[error("{}", self.message())]
    Missing,
    #[error("{}", self.message())]
    Ambiguous,
    #[error("{}", self.message())]
    Disabled,
    #[error("{}", self.message())]
    Password,
    #[error("{}", self.message())]
    Unsupported,
    #[error("{}", self.message())]
    TooLarge,
    #[error("{}", self.message())]
    Stopped,
    #[error("{}", self.message())]
    Failed,
    #[error("{}", self.message())]
    Unclear,
    /// The program took the request; the window does not show the result.
    #[error("{}", self.message())]
    NotShown,
}

impl ActError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Off => "Ekran yardımcısı kapalı.",
            Self::Unavailable => {
                "Pencerede işlem yapmak bu bilgisayarda ya da bu programda henüz kullanılamıyor."
            }
            Self::NoSuchWindow => "Böyle bir pencere yok ya da izin verilmiyor. Bir şey yapılmadı.",
            Self::Changed => {
                "Pencere artık okunduğu andakinden farklı bir şey gösteriyor ya da program değişti. Hiçbir şey yapılmadı; pencereyi yeniden oku."
            }
            Self::Missing => {
                "Onaylanan öğe pencerede aynı adla ve aynı yerde bulunamadı. Hiçbir şey yapılmadı; pencereyi yeniden oku."
            }
            Self::Ambiguous => {
                "Pencerede bu türde ve bu adda birden fazla öğe var, hangisi olduğu kesin değil. Hiçbir şey yapılmadı."
            }
            Self::Disabled => "Bu öğe şu anda kullanılamıyor (devre dışı). Hiçbir şey yapılmadı.",
            Self::Password => "Şifre kutularına dokunulmaz. Hiçbir şey yapılmadı.",
            Self::Unsupported => {
                "Bu öğede bu işlem yapılamıyor. Hiçbir şey yapılmadı; kullanıcı programda kendisi yapabilir."
            }
            Self::TooLarge => {
                "Pencere, değişmediğini ve öğenin tek olduğunu kesin görebilmek için fazla büyük. Hiçbir şey yapılmadı."
            }
            Self::Stopped => {
                "Fare hareket ettiği, fare düğmesi ya da Boşluk ya da Enter tuşu basılı olduğu, Esc'e basıldığı ya da işlem durdurulduğu için hiçbir şey yapılmadı."
            }
            Self::Failed => "Pencereye ulaşılamadı. Hiçbir şey yapılmadı.",
            Self::Unclear => {
                "İşlem yapılmış da olabilir, yapılmamış da. Kendiliğinden tekrar deneme; screen_read ile pencereyi yeniden oku ve kullanıcıya pencereye bakmasını söyle."
            }
            Self::NotShown => {
                "Program isteği aldı ama pencerede istenen sonuç görünmüyor; program onu uygulamamış ya da başka biçimde göstermiş olabilir. Kendiliğinden tekrar deneme; screen_read ile pencereyi yeniden oku ve kullanıcıya pencereye bakmasını söyle."
            }
        }
    }
}

/// How an action that reached the program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Done {
    /// The program took it; what it did cannot be seen from the element.
    Sent,
    /// The element was seen as asked afterwards.
    Confirmed,
    /// The check box already was as asked.
    Already,
}

pub(crate) type Answer = Result<Done, ActError>;

/// What an element shows after an action.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone)]
pub(crate) enum Shown {
    Selected(bool),
    /// `None` for the third state of a box.
    Checked(Option<bool>),
    Value(String),
}

/// How many times the element is looked at before giving up, and the pause
/// between two looks: about half a second in all.
#[cfg_attr(not(windows), allow(dead_code))]
const LOOKS: u32 = 10;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const LOOK_PAUSE: Duration = Duration::from_millis(50);

/// Line breaks and the space around a value are the program's business.
fn tidy(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_owned()
}

/// Whether `shown` is what `action` asked for. A value the program reformatted
/// or shortened is not: the user has to see what is really there.
#[cfg_attr(not(windows), allow(dead_code))]
fn shows(action: &Action, shown: &Shown) -> bool {
    match (action, shown) {
        (Action::Choose, Shown::Selected(selected)) => *selected,
        (Action::Tick, Shown::Checked(checked)) => *checked == Some(true),
        (Action::Untick, Shown::Checked(checked)) => *checked == Some(false),
        (Action::Write(text), Shown::Value(value)) => tidy(text) == tidy(value),
        _ => false,
    }
}

/// Looks, pausing in between, until the element shows what was asked. Only
/// looks: nothing is ever done again. `look` answers `None` if it cannot tell.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn confirmed(
    action: &Action,
    mut look: impl FnMut() -> Option<Shown>,
    mut pause: impl FnMut(),
) -> Answer {
    for count in 0..LOOKS {
        if count > 0 {
            pause();
        }
        if look().is_some_and(|shown| shows(action, &shown)) {
            return Ok(Done::Confirmed);
        }
    }
    Err(ActError::NotShown)
}

/// A name with everything that does not show on a screen taken out, so that
/// two names that look the same compare the same.
pub(crate) fn bare(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !c.is_control()
                && !matches!(
                    c,
                    '\u{00AD}'
                        | '\u{034F}'
                        | '\u{061C}'
                        | '\u{115F}'..='\u{1160}'
                        | '\u{17B4}'..='\u{17B5}'
                        | '\u{180B}'..='\u{180F}'
                        | '\u{200B}'..='\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2060}'..='\u{206F}'
                        | '\u{3164}'
                        | '\u{FE00}'..='\u{FE0F}'
                        | '\u{FEFF}'
                        | '\u{FFA0}'
                        | '\u{FFF0}'..='\u{FFFB}'
                        | '\u{E0000}'..='\u{E0FFF}'
                )
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Frames are never acted on, and whether they are reported depends on their
/// content, so they are not counted.
fn counts(element: &Element) -> bool {
    !matches!(element.role, Role::Group | Role::Other)
}

/// The one element of `elements` with this role whose name `matches`, with its
/// index, checked for everything that rules out acting on it.
fn single(
    elements: &[Element],
    role: Role,
    matches: impl Fn(&str) -> bool,
) -> Result<usize, ActError> {
    let mut found = elements
        .iter()
        .enumerate()
        .filter(|(_, e)| e.role == role && matches(&e.name));
    let (index, element) = found.next().ok_or(ActError::Missing)?;
    if found.next().is_some() {
        return Err(ActError::Ambiguous);
    }
    if element.password {
        Err(ActError::Password)
    } else if element.states.disabled {
        Err(ActError::Disabled)
    } else if element.name.chars().count() >= MAX_NAME_CHARS {
        // Possibly cut: what was not read cannot be shown to the user.
        Err(ActError::Unsupported)
    } else {
        Ok(index)
    }
}

fn describe_at(elements: &[Element], index: usize) -> Described {
    let element = &elements[index];
    Described {
        role: element.role,
        name: element.name.clone(),
        position: elements[..index].iter().filter(|e| counts(e)).count() as u32,
        depth: element.depth,
    }
}

/// The element of a reading that the caller means, by role and a test of the
/// name. Fails unless exactly one fits and it may be acted on.
pub fn describe(
    snapshot: &Snapshot,
    role: Role,
    matches: impl Fn(&str) -> bool,
) -> Result<Described, ActError> {
    let index = single(&snapshot.elements, role, matches)?;
    Ok(describe_at(&snapshot.elements, index))
}

/// The index of `wanted` in a fresh reading, which must have seen every
/// element.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn pick(
    snapshot: &Snapshot,
    complete: bool,
    wanted: &Described,
) -> Result<usize, ActError> {
    if !complete {
        return Err(ActError::TooLarge);
    }
    let name = bare(&wanted.name);
    let index = single(&snapshot.elements, wanted.role, |other| bare(other) == name)?;
    if describe_at(&snapshot.elements, index) == *wanted {
        Ok(index)
    } else {
        Err(ActError::Missing)
    }
}

/// A digest of what the window shows of a record: role, name, content, check
/// and selection of every field, document, box, button of a choice, list, tree
/// and table item, and of anything selected. Two readings of the same record
/// give the same digest in the same program; it is never stored or shown.
///
/// Left out, so that a clock or a counter does not stop every action: the
/// status bar, progress bars, sliders and plain text, except text that is part
/// of the question (in the window's `title` or the target's name). So a record
/// that differs only in read-only labels is not noticed. Nor is a difference in
/// what a reading does not hold: past the first characters of a long content,
/// a password box's content, controls of a kind of their own and parts drawn by
/// another program.
pub fn record_digest(snapshot: &Snapshot, title: &str, target: &Described) -> u64 {
    let quoted = [bare(title), bare(&target.name)];
    let mut hasher = DefaultHasher::new();
    // The depth of the status bar being passed over.
    let mut status = None;
    for element in &snapshot.elements {
        if status.is_some_and(|depth| element.depth > depth) {
            continue;
        }
        status = (element.role == Role::StatusBar).then_some(element.depth);
        let shows = match element.role {
            Role::Edit
            | Role::Document
            | Role::ComboBox
            | Role::CheckBox
            | Role::RadioButton
            | Role::ListItem
            | Role::TreeItem
            | Role::Row
            | Role::Cell => true,
            Role::Text => {
                let text = bare(&element.name);
                text.chars().count() >= 3 && quoted.iter().any(|q| q.contains(&text))
            }
            Role::StatusBar | Role::Progress | Role::Slider => false,
            _ => element.states.selected,
        };
        if shows {
            element.role.hash(&mut hasher);
            element.name.hash(&mut hasher);
            element
                .value
                .as_ref()
                .filter(|_| !element.password)
                .hash(&mut hasher);
            element.states.checked.hash(&mut hasher);
            element.states.selected.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Whether the user took over: Esc, or the pointer moved from where it was.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn took_over(start: (i32, i32), now: (i32, i32), escape: bool) -> bool {
    escape || (now.0 - start.0).abs() > MOUSE_SLACK || (now.1 - start.1).abs() > MOUSE_SLACK
}

/// What one look says while waiting for the pointer to rest.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Rest {
    /// It has rested; this is where the watch starts.
    At((i32, i32)),
    Moving,
    Stop,
}

/// One look, `elapsed` after the wait began. `still` is where the pointer came
/// to be and when; the first look sets it. `now` is `None` if the pointer
/// cannot be read. `held` is whether Space, Enter or a mouse button is down: a
/// key would repeat into the window the action brings to the front, and some
/// programs drop a choice made while a button is down.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn rest(
    still: &mut Option<((i32, i32), Duration)>,
    now: Option<(i32, i32)>,
    escape: bool,
    held: bool,
    elapsed: Duration,
) -> Rest {
    let Some(now) = now.filter(|_| !escape) else {
        return Rest::Stop;
    };
    let since = match *still {
        Some((at, since)) if !held && !took_over(at, now, false) => since,
        _ => {
            *still = (!held).then_some((now, elapsed));
            elapsed
        }
    };
    if elapsed.saturating_sub(since) >= REST {
        Rest::At(now)
    } else if elapsed >= REST_LIMIT {
        Rest::Stop
    } else {
        Rest::Moving
    }
}

struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs one action child. `confirm` is asked when the child is ready to act;
/// only if it and `cancel` allow is the child told to go. Blocks for at most
/// about `timeout`.
pub(crate) fn run(
    mut command: Command,
    request: &ActRequest,
    timeout: Duration,
    cancel: &AtomicBool,
    confirm: &dyn Fn() -> bool,
) -> Answer {
    if cancel.load(Ordering::SeqCst) {
        return Err(ActError::Stopped);
    }
    let mut request = serde_json::to_vec(request).map_err(|_| ActError::Failed)?;
    request.push(b'\n');
    let deadline = Instant::now() + timeout;
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ActError::Failed)?;
    let mut child = Guard(child);
    let mut stdin = child.0.stdin.take().ok_or(ActError::Failed)?;
    let stdout = child.0.stdout.take().ok_or(ActError::Failed)?;

    // Written on a thread so that a child that does not read blocks nobody.
    // The pipe stays open: its end tells the child that the parent is gone.
    let (go, when_go) = mpsc::channel::<()>();
    thread::spawn(move || {
        if stdin.write_all(&request).is_err() {
            return;
        }
        if when_go.recv().is_ok() {
            let _ = stdin.write_all(format!("{GO}\n").as_bytes());
        }
        // Held until the parent drops its end.
        let _ = when_go.recv();
    });
    let (lines, from_child) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout.take(MAX_ANSWER)).lines() {
            let Ok(line) = line else { return };
            if lines.send(line).is_err() {
                return;
            }
        }
    });

    let mut told_to_go = false;
    let lost = |told_to_go: bool, otherwise: ActError| -> Answer {
        Err(if told_to_go {
            ActError::Unclear
        } else {
            otherwise
        })
    };
    loop {
        if cancel.load(Ordering::SeqCst) {
            return lost(told_to_go, ActError::Stopped);
        }
        match from_child.recv_timeout(POLL) {
            Ok(line) if line == READY && !told_to_go => {
                if !confirm() {
                    return Err(ActError::Changed);
                }
                if cancel.load(Ordering::SeqCst) {
                    return Err(ActError::Stopped);
                }
                told_to_go = true;
                let _ = go.send(());
            }
            Ok(line) => {
                return match serde_json::from_str::<Answer>(&line) {
                    // Success without having been told to act is not believed.
                    Ok(Ok(_)) if !told_to_go => Err(ActError::Failed),
                    Ok(answer) => answer,
                    Err(_) => lost(told_to_go, ActError::Failed),
                };
            }
            Err(RecvTimeoutError::Disconnected) => return lost(told_to_go, ActError::Failed),
            Err(RecvTimeoutError::Timeout) => {
                if Instant::now() >= deadline {
                    return lost(told_to_go, ActError::Failed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
