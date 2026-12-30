//! Reading and operating one window the user has allowed.
//!
//! Nothing here simulates the mouse or keyboard or takes pictures; [`act`]
//! uses accessibility patterns only. The window is read in a child
//! process ([`runner`](evren_child::runner)) that is killed when it hangs; the parent asks
//! [`ScreenControl::check`] before and after, and takes from the child only
//! what [`Snapshot::is_within_limits`] accepts.
//!
//! Windows only so far. A system adds two private modules: one that lists
//! windows ([`Desktop`]) and one that implements [`tree::Node`].

#![forbid(unsafe_code)]

pub mod act;
mod helper;
pub mod tree;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod windows;

use std::{path::PathBuf, sync::atomic::AtomicBool};

use evren_policy::screen::{Elevation, ProgramFacts, ScreenControl};
use thiserror::Error;

pub use act::{ActError, ActRequest, Action, Described, Done, record_digest};
pub use evren_child::runner;
pub use helper::{ACT_ARGUMENT, ChildReader, HELPER_ARGUMENT, ReadRequest, Reader, helper_main};
pub use tree::{Element, Role, Snapshot, States};

/// Whether windows can be read on this system.
pub const AVAILABLE: bool = cfg!(windows);
/// Windows offered at once.
const MAX_LISTED: usize = 30;
const MAX_TITLE_CHARS: usize = 200;

/// A top level window and the process that owns it. `Debug` is left out on
/// purpose: a title can hold personal data.
#[derive(Clone, PartialEq, Eq)]
pub struct Window {
    pub id: i64,
    pub process: u32,
    /// The full path of the process image, taken from the process id.
    pub program: PathBuf,
    pub elevation: Elevation,
    pub title: String,
}

/// The windows on the screen.
pub trait Desktop: Send + Sync {
    /// The visible, titled windows of other processes.
    fn windows(&self) -> Vec<Window>;

    fn window(&self, id: i64) -> Option<Window>;
}

/// The windows of this computer; empty where reading is not available.
pub fn system_desktop() -> Box<dyn Desktop> {
    #[cfg(windows)]
    {
        Box::new(windows::SystemDesktop)
    }
    #[cfg(not(windows))]
    {
        struct NoDesktop;
        impl Desktop for NoDesktop {
            fn windows(&self) -> Vec<Window> {
                Vec::new()
            }
            fn window(&self, _id: i64) -> Option<Window> {
                None
            }
        }
        Box::new(NoDesktop)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ReadError {
    #[error("{}", self.message())]
    Off,
    #[error("{}", self.message())]
    Unavailable,
    /// Also for a window that exists but may not be read.
    #[error("{}", self.message())]
    NoSuchWindow,
    #[error("{}", self.message())]
    Changed,
    #[error("{}", self.message())]
    TimedOut,
    #[error("{}", self.message())]
    Failed,
}

impl ReadError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Off => "Ekran yardımcısı kapalı.",
            Self::Unavailable => {
                "Pencere okuma bu bilgisayarda ya da bu programda henüz kullanılamıyor."
            }
            Self::NoSuchWindow => {
                "Böyle bir pencere yok ya da okunmasına izin verilmiyor. Pencere listesini yeniden al."
            }
            Self::Changed => {
                "Pencere değişti ya da kapandı, bu yüzden içeriği kullanılmadı. İstersen yeniden dene."
            }
            Self::TimedOut => {
                "Pencere süresinde yanıt vermedi. Program meşgul olabilir; biraz sonra yeniden dene."
            }
            Self::Failed => "Pencere okunamadı.",
        }
    }
}

/// A window of an allowed program, as it was when it was looked up.
#[derive(Clone, PartialEq, Eq)]
pub struct Target(Window);

impl Target {
    pub fn id(&self) -> i64 {
        self.0.id
    }

    /// The file name of the program, without its folder.
    pub fn program(&self) -> String {
        let path = self.0.program.to_string_lossy();
        path.rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }
}

/// The screen reader under the user's switch and list.
pub struct Screen {
    control: ScreenControl,
    desktop: Box<dyn Desktop>,
    reader: Box<dyn Reader>,
}

impl Screen {
    pub fn system(control: ScreenControl) -> Self {
        Self::new(control, system_desktop(), Box::new(ChildReader::system()))
    }

    pub fn new(control: ScreenControl, desktop: Box<dyn Desktop>, reader: Box<dyn Reader>) -> Self {
        Self {
            control,
            desktop,
            reader,
        }
    }

    pub fn enabled(&self) -> bool {
        self.control.state().enabled
    }

    /// The window as a target, if its program may be read right now. This is
    /// the only way a title gets out.
    fn allowed(&self, mut window: Window) -> Option<Target> {
        self.control
            .check(&ProgramFacts {
                path: &window.program,
                elevation: window.elevation,
            })
            .ok()?;
        if let Some((end, _)) = window.title.char_indices().nth(MAX_TITLE_CHARS) {
            window.title.truncate(end);
        }
        Some(Target(window))
    }

    /// The windows of allowed programs.
    pub fn windows(&self) -> Result<Vec<Target>, ReadError> {
        if !self.enabled() {
            return Err(ReadError::Off);
        }
        Ok(self
            .desktop
            .windows()
            .into_iter()
            .filter_map(|window| self.allowed(window))
            .take(MAX_LISTED)
            .collect())
    }

    pub fn target(&self, id: i64) -> Result<Target, ReadError> {
        if !self.enabled() {
            return Err(ReadError::Off);
        }
        self.desktop
            .window(id)
            .and_then(|window| self.allowed(window))
            .ok_or(ReadError::NoSuchWindow)
    }

    /// Reads `target`, which must still be what it was. Blocks while the child
    /// runs. What was read is dropped unless the same program still owns the
    /// window afterwards and may still be read.
    pub fn read(&self, target: &Target) -> Result<Snapshot, ReadError> {
        if self.target(target.id())? != *target {
            return Err(ReadError::Changed);
        }
        let window = &target.0;
        let snapshot = self.reader.read(&ReadRequest {
            window: window.id,
            process: window.process,
            program: window.program.to_string_lossy().into_owned(),
        })?;
        let after = self.target(target.id()).map_err(|_| ReadError::Changed)?;
        if after.0.process != window.process || after.0.program != window.program {
            return Err(ReadError::Changed);
        }
        Ok(snapshot)
    }

    /// Does one approved action on `target`, which must still be what it was
    /// and may still be operated, here and again when the child is ready.
    /// Blocks while the child runs. Setting `cancel` kills it. `record` is
    /// [`record_digest`] of the reading the approval was asked on; the child
    /// does nothing if the window shows another one now.
    pub fn act(
        &self,
        target: &Target,
        element: &Described,
        record: u64,
        action: &Action,
        cancel: &AtomicBool,
    ) -> Result<Done, ActError> {
        let unchanged = || self.target(target.id()).is_ok_and(|now| now == *target);
        if !self.enabled() {
            return Err(ActError::Off);
        }
        if !unchanged() {
            return Err(ActError::Changed);
        }
        let window = &target.0;
        let request = ActRequest {
            window: window.id,
            process: window.process,
            program: window.program.to_string_lossy().into_owned(),
            title: window.title.clone(),
            target: element.clone(),
            action: action.clone(),
            record,
        };
        self.reader.act(&request, cancel, &unchanged)
    }
}

#[cfg(test)]
mod tests;
