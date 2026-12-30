//! The screen helper's switch and its list of programs. Every decision is
//! [`ScreenControl`]'s. The page never names a program by path: it gets handles
//! for the programs this side found. Window titles are shown to the user and
//! kept nowhere.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use evren_policy::audit::AuditLog;
use evren_policy::screen::{Elevation, ProgramFacts, ScreenControl, ScreenError};
use evren_screen::Window;
use serde::Serialize;

use super::folder::shown;
use super::{Bridge, CommandError, blocking, lock};

/// Programs offered at once from the open windows.
const MAX_OFFERED: usize = 40;
const MAX_TITLE_CHARS: usize = 120;
const UNAVAILABLE: &str = "Ekran yardımcısı bu işletim sisteminde kullanılamıyor.";

/// What each handle stands for. A handle is never reused.
#[derive(Default)]
pub(super) struct Handles(Mutex<Vec<(PathBuf, Elevation)>>);

impl Handles {
    fn of(&self, path: &Path, elevation: Elevation) -> u64 {
        let mut known = lock(&self.0);
        let at = match known.iter().position(|(p, _)| p == path) {
            Some(at) => {
                known[at].1 = elevation;
                at
            }
            None => {
                known.push((path.to_owned(), elevation));
                known.len() - 1
            }
        };
        at as u64 + 1
    }

    fn get(&self, id: u64) -> Result<(PathBuf, Elevation), CommandError> {
        let at = usize::try_from(id).ok().and_then(|id| id.checked_sub(1));
        at.and_then(|at| lock(&self.0).get(at).cloned())
            .ok_or_else(|| {
                CommandError::new(
                    "not_found",
                    "Bu program artık listede yok. Listeyi yenileyip tekrar dene.",
                )
            })
    }
}

#[derive(Debug, Serialize)]
pub struct ScreenProgram {
    pub id: u64,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenStatus {
    /// Windows can be read on this system.
    pub available: bool,
    pub enabled: bool,
    pub locked: bool,
    pub explanation: &'static str,
    pub programs: Vec<ScreenProgram>,
    /// The open conversation gets the screen tools only when a new one starts.
    pub next_chat: bool,
}

/// A program that has a window open right now.
#[derive(Debug, Serialize)]
pub struct ScreenWindow {
    pub id: u64,
    pub program: String,
    pub title: String,
    /// Why it cannot be chosen.
    pub refusal: Option<String>,
    pub added: bool,
}

fn file_name(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    shown(name.as_ref())
}

fn screen_error(error: ScreenError) -> CommandError {
    let code = match error {
        ScreenError::Locked(_) => "locked",
        _ => "refused",
    };
    CommandError::new(code, error.to_string())
}

fn same_program(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Bridge {
    fn screen_control(&self) -> Result<ScreenControl, CommandError> {
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let control = ScreenControl::new(self.policy.clone(), data_dir);
        // The program folders of the tests are not on this computer.
        #[cfg(test)]
        let control = control.with_folder_listing(tests::no_engine);
        Ok(control)
    }

    fn screen_supported(&self) -> Result<(), CommandError> {
        if self.host.screen_available {
            Ok(())
        } else {
            Err(CommandError::new("refused", UNAVAILABLE))
        }
    }

    pub async fn screen_status(&self) -> Result<ScreenStatus, CommandError> {
        let control = self.screen_control()?;
        let (state, programs) = blocking(move || (control.state(), control.programs())).await?;
        let available = self.host.screen_available;
        let enabled = available && state.enabled;
        let programs = programs
            .into_iter()
            .map(|path| ScreenProgram {
                id: self.screen.of(Path::new(&path), Elevation::Normal),
                name: file_name(&path),
                path: shown(path.as_ref()),
            })
            .collect();
        Ok(ScreenStatus {
            available,
            enabled,
            locked: state.locked,
            explanation: state.explanation,
            programs,
            next_chat: enabled && self.screen_tools_wait(),
        })
    }

    /// Turning it off works at every moment and ends a run that is using the
    /// screen; turning it on is refused while the agent works.
    pub async fn screen_set(&self, on: bool) -> Result<ScreenStatus, CommandError> {
        let slot = if on {
            self.screen_supported()?;
            Some(self.quiet().await?)
        } else {
            self.chat.gate.stop_if_on_screen();
            None
        };
        let control = self.screen_control()?;
        let audit = self.change_audit().await?;
        blocking(move || control.set_enabled(on, &audit).map(drop))
            .await?
            .map_err(screen_error)?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        self.saved_settings(data_dir).await?;
        match slot {
            Some(mut slot) => self.apply_to_slot(&mut slot).await?,
            None => self.apply_if_free().await?,
        }
        self.screen_status().await
    }

    /// The programs that have a window open, one entry each.
    pub async fn screen_windows(&self) -> Result<Vec<ScreenWindow>, CommandError> {
        self.screen_supported()?;
        let control = self.screen_control()?;
        let desktop = Arc::clone(&self.host.desktop);
        let found = blocking(move || {
            let chosen = control.programs();
            let mut windows: Vec<Window> = desktop.windows();
            // An elevated window of a program speaks for all of them.
            windows.sort_by_key(|window| window.elevation == Elevation::Normal);
            let mut seen: Vec<String> = Vec::new();
            let mut found = Vec::new();
            for window in windows {
                let path = window.program.to_string_lossy().into_owned();
                if seen.iter().any(|other| same_program(other, &path)) {
                    continue;
                }
                if found.len() == MAX_OFFERED {
                    break;
                }
                seen.push(path.clone());
                let facts = ProgramFacts {
                    path: &window.program,
                    elevation: window.elevation,
                };
                let refusal = control.refusal(&facts).map(|refusal| refusal.to_string());
                let added = chosen.iter().any(|other| same_program(other, &path));
                found.push((window, path, refusal, added));
            }
            found
        })
        .await?;
        let mut offered: Vec<_> = found
            .into_iter()
            .map(|(window, path, refusal, added)| {
                let title: String = window.title.chars().take(MAX_TITLE_CHARS).collect();
                ScreenWindow {
                    id: self.screen.of(&window.program, window.elevation),
                    program: file_name(&path),
                    title: shown(title.as_ref()),
                    refusal,
                    added,
                }
            })
            .collect();
        offered.sort_by_key(|window| (window.refusal.is_some(), window.program.to_lowercase()));
        Ok(offered)
    }

    /// Asked before the file dialog opens.
    pub fn screen_may_add(&self) -> Result<(), CommandError> {
        self.screen_supported()?;
        self.chat.gate.while_idle(|| ())
    }

    pub async fn screen_add(&self, id: u64) -> Result<ScreenStatus, CommandError> {
        let (path, elevation) = self.screen.get(id)?;
        self.add_program(path, elevation).await
    }

    /// `path` comes from the file dialog, never from the interface.
    pub async fn screen_add_path(&self, path: PathBuf) -> Result<ScreenStatus, CommandError> {
        self.add_program(path, Elevation::Normal).await
    }

    async fn add_program(
        &self,
        path: PathBuf,
        elevation: Elevation,
    ) -> Result<ScreenStatus, CommandError> {
        self.screen_supported()?;
        let slot = self.quiet().await?;
        let control = self.screen_control()?;
        let audit: AuditLog = self.change_audit().await?;
        blocking(move || {
            let facts = ProgramFacts {
                path: &path,
                elevation,
            };
            if let Some(refusal) = control.refusal(&facts) {
                return Err(ScreenError::Refused(refusal));
            }
            control.add(&path, &audit)
        })
        .await?
        .map_err(screen_error)?;
        drop(slot);
        self.screen_status().await
    }

    /// Narrows what the helper may do, so it works during a run too.
    pub async fn screen_remove(&self, id: u64) -> Result<ScreenStatus, CommandError> {
        let (path, _) = self.screen.get(id)?;
        let control = self.screen_control()?;
        let audit = self.change_audit().await?;
        blocking(move || control.remove(&path, &audit))
            .await?
            .map_err(screen_error)?;
        self.screen_status().await
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::FakeDesktop;
