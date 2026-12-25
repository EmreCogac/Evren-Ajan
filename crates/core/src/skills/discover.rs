//! Finds skills: the ones compiled into the program and the ones in local
//! folders the caller names. There is no other source; nothing is fetched.
//!
//! A user folder holds `<name>/SKILL.md`. It is opened as a [`Workspace`], so
//! the same rules as for file tools keep every read inside it: no symbolic
//! links, junctions, hard links or special files below the folder. The text is
//! read once, here, and served from memory afterwards.
//!
//! The result is in name order, whatever the file system returns, so the
//! prompt built from it stays the same between runs. Equal names never replace
//! each other: a built-in skill wins over a user one, and between folders the
//! first one wins. The loser is reported as a problem.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    ffi::OsString,
    fmt, fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use thiserror::Error;

use super::parse::{MAX_NAME_CHARS, MAX_SKILL_BYTES, Skill, SkillError, is_hidden, parse_skill};
use crate::paths::{Existence, FileAccess, PathError, Workspace};

/// Most entries a skill folder may hold; a fuller one is not read at all.
pub const MAX_FOLDER_ENTRIES: usize = 200;
/// Most skills taken from user folders together.
pub const MAX_USER_SKILLS: usize = 64;

const SKILL_FILE: &str = "SKILL.md";

/// The `skills/` folder of the repository, as of the build.
const BUILT_IN: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/builtin_skills.rs"));

/// Where a skill came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillOrigin {
    BuiltIn,
    /// Index into the folders given to [`discover`].
    User {
        folder: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSkill {
    /// `skill.name` is also the name of its folder.
    pub skill: Skill,
    pub origin: SkillOrigin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ProblemReason {
    #[error("{0}")]
    Invalid(SkillError),
    #[error("{0}")]
    Path(PathError),
    #[error("Klasörde SKILL.md dosyası yok. Dosya adı tam olarak böyle yazılmalı.")]
    NoSkillFile,
    #[error("Klasör adı ile SKILL.md içindeki 'name' aynı olmalı.")]
    NameDiffers,
    #[error("Bu adda hazır bir skill var. Kendi skill'ine başka bir ad ver.")]
    BuiltInName,
    #[error("Bu adda başka bir skill zaten yüklendi. Birinin adını değiştir.")]
    DuplicateName,
    #[error("Skill klasöründe çok fazla öğe var (en fazla 200). Hiçbiri yüklenmedi.")]
    TooManyEntries,
    #[error("En fazla 64 skill eklenebilir. Kullanmadıklarını kaldır.")]
    TooManySkills,
}

/// Something that was not loaded, to show to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillProblem {
    pub origin: SkillOrigin,
    /// The entry's name, made safe to display; `None` for the folder itself.
    pub entry: Option<String>,
    pub reason: ProblemReason,
}

impl fmt::Display for SkillProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.entry {
            Some(entry) => write!(f, "{entry}: {}", self.reason),
            None => write!(f, "Skill klasörü: {}", self.reason),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SkillSet {
    skills: BTreeMap<String, LoadedSkill>,
    problems: Vec<SkillProblem>,
}

impl SkillSet {
    /// All skills in name order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &LoadedSkill> {
        self.skills.values()
    }

    /// The skill with exactly this name. The name is only looked up, never
    /// used as a path.
    pub fn get(&self, name: &str) -> Option<&LoadedSkill> {
        self.skills.get(name)
    }

    pub fn problems(&self) -> &[SkillProblem] {
        &self.problems
    }

    fn problem(&mut self, origin: SkillOrigin, entry: Option<&str>, reason: ProblemReason) {
        let entry = entry.map(|name| {
            name.chars()
                .take(MAX_NAME_CHARS)
                .map(|c| {
                    if is_hidden(c) || c.is_control() {
                        '?'
                    } else {
                        c
                    }
                })
                .collect()
        });
        self.problems.push(SkillProblem {
            origin,
            entry,
            reason,
        });
    }

    fn add(
        &mut self,
        folder_name: &str,
        bytes: &[u8],
        origin: SkillOrigin,
    ) -> Result<(), ProblemReason> {
        let skill = parse_skill(bytes).map_err(ProblemReason::Invalid)?;
        if skill.name != folder_name {
            return Err(ProblemReason::NameDiffers);
        }
        let user_skills = self
            .skills
            .values()
            .filter(|loaded| loaded.origin != SkillOrigin::BuiltIn)
            .count();
        match self.skills.entry(skill.name.clone()) {
            Entry::Occupied(taken) if taken.get().origin == SkillOrigin::BuiltIn => {
                Err(ProblemReason::BuiltInName)
            }
            Entry::Occupied(_) => Err(ProblemReason::DuplicateName),
            Entry::Vacant(_)
                if origin != SkillOrigin::BuiltIn && user_skills >= MAX_USER_SKILLS =>
            {
                Err(ProblemReason::TooManySkills)
            }
            Entry::Vacant(slot) => {
                slot.insert(LoadedSkill { skill, origin });
                Ok(())
            }
        }
    }
}

/// Loads the built-in skills and those in `folders`. A folder that does not
/// exist is skipped. Never fails: what cannot be loaded is in
/// [`SkillSet::problems`].
pub fn discover(folders: &[PathBuf]) -> SkillSet {
    discover_with(BUILT_IN, folders)
}

fn discover_with(built_in: &[(&str, &[u8])], folders: &[PathBuf]) -> SkillSet {
    let mut set = SkillSet::default();
    for (name, bytes) in built_in {
        if let Err(reason) = set.add(name, bytes, SkillOrigin::BuiltIn) {
            set.problem(SkillOrigin::BuiltIn, Some(name), reason);
        }
    }
    for (folder, path) in folders.iter().enumerate() {
        scan(&mut set, SkillOrigin::User { folder }, path);
    }
    set
}

fn scan(set: &mut SkillSet, origin: SkillOrigin, path: &Path) {
    let missing =
        matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound);
    if missing {
        return;
    }
    let opened = Workspace::open(path)
        .map_err(ProblemReason::Path)
        .and_then(|workspace| Ok((entry_names(&workspace)?, workspace)));
    let (names, workspace) = match opened {
        Ok(opened) => opened,
        Err(reason) => return set.problem(origin, None, reason),
    };
    for name in names {
        let Some(name) = name.to_str() else {
            let reason = ProblemReason::Path(PathError::InvalidCharacters);
            set.problem(origin, Some(&name.to_string_lossy()), reason);
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        match read_skill(&workspace, name) {
            // A plain file next to the skill folders is not a skill.
            Ok(None) => {}
            Ok(Some(bytes)) => {
                if let Err(reason) = set.add(name, &bytes, origin) {
                    set.problem(origin, Some(name), reason);
                }
            }
            Err(reason) => set.problem(origin, Some(name), reason),
        }
    }
}

/// The names directly in the folder, sorted. Listed by path only so that links
/// can be reported; each name is then looked up again through the boundary.
fn entry_names(workspace: &Workspace) -> Result<Vec<OsString>, ProblemReason> {
    let io = |error: io::Error| ProblemReason::Path(PathError::Io(error.kind()));
    let mut names = Vec::new();
    for entry in fs::read_dir(workspace.root()).map_err(io)? {
        if names.len() == MAX_FOLDER_ENTRIES {
            return Err(ProblemReason::TooManyEntries);
        }
        names.push(entry.map_err(io)?.file_name());
    }
    names.sort();
    Ok(names)
}

/// The bytes of `<name>/SKILL.md`, or `None` when `name` is a plain file.
fn read_skill(workspace: &Workspace, name: &str) -> Result<Option<Vec<u8>>, ProblemReason> {
    let resolve = |relative: &str| workspace.resolve(relative, Existence::MustExist);
    if !resolve(name).map_err(ProblemReason::Path)?.is_dir() {
        return Ok(None);
    }
    let target = resolve(&format!("{name}/{SKILL_FILE}")).map_err(|error| match error {
        PathError::NotFound | PathError::NameMismatch => ProblemReason::NoSkillFile,
        other => ProblemReason::Path(other),
    })?;
    let file = workspace
        .open_file(&target, FileAccess::Read)
        .map_err(ProblemReason::Path)?;
    let mut bytes = Vec::new();
    // One byte over the limit is enough for the parser to refuse it.
    file.take(MAX_SKILL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ProblemReason::Path(PathError::Io(error.kind())))?;
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests;
