//! Skills: what is installed, and adding or removing the user's own. A file is
//! only added after the user saw its content, and exactly that content is kept.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use evren_core::paths::{Existence, FileAccess, PathError, Workspace};
use evren_core::skills::{
    MAX_SKILL_BYTES, MAX_USER_SKILLS, Skill, SkillOrigin, discover, parse_skill,
    validate_skill_name,
};
use evren_policy::audit::{AuditLog, Outcome};
use serde::Serialize;

use super::folder::{is_network, path_error};
use super::{Bridge, CommandError, blocking, lock};

/// The folder in the data folder that the command line reads as well.
const SKILLS_DIR: &str = "skills";
const SKILL_FILE: &str = "SKILL.md";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub source: &'static str,
    pub ignored_fields: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct SkillList {
    pub skills: Vec<SkillInfo>,
    pub problems: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillPreview {
    pub name: String,
    pub description: String,
    pub body: String,
    pub ignored_fields: Vec<String>,
    /// A skill with this name is installed; only the user's own can be replaced.
    pub exists: bool,
}

pub(super) struct Previewed {
    name: String,
    bytes: Vec<u8>,
    /// The user already had this one, and was told so.
    replaces: bool,
}

fn refused(message: &str) -> CommandError {
    CommandError::new("refused", message)
}

fn is_built_in(name: &str) -> bool {
    discover(&[]).get(name).is_some()
}

fn relative(name: &str) -> String {
    format!("{SKILLS_DIR}/{name}/{SKILL_FILE}")
}

fn user_has(data_dir: &Path, name: &str) -> bool {
    fs::symlink_metadata(data_dir.join(relative(name))).is_ok()
}

/// Reads a skill file under the same rules as a file in the working folder.
fn read_file(path: &Path) -> Result<Vec<u8>, CommandError> {
    if is_network(path) {
        return Err(path_error(PathError::RemoteRoot));
    }
    let (Some(parent), Some(file)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return Err(path_error(PathError::InvalidCharacters));
    };
    let workspace = Workspace::open(parent).map_err(path_error)?;
    let target = workspace
        .resolve(file, Existence::MustExist)
        .map_err(path_error)?;
    let file = workspace
        .open_file(&target, FileAccess::Read)
        .map_err(path_error)?;
    let mut bytes = Vec::new();
    // One byte over the limit is enough for the parser to refuse it.
    file.take(MAX_SKILL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| path_error(PathError::Io(error.kind())))?;
    Ok(bytes)
}

fn install(data_dir: &Path, skill: &Previewed) -> Result<(), CommandError> {
    fs::create_dir_all(data_dir).map_err(|error| path_error(PathError::Io(error.kind())))?;
    let workspace = Workspace::open(data_dir).map_err(path_error)?;
    let target = workspace
        .resolve(&relative(&skill.name), Existence::MayBeNew)
        .map_err(path_error)?;
    if target.exists() {
        if !skill.replaces {
            return Err(refused(
                "Bu adda bir skill bu arada eklenmiş. Dosyayı yeniden seçip bak.",
            ));
        }
        return workspace
            .replace_file(&target, &skill.bytes)
            .map_err(path_error);
    }
    let own = discover(&[data_dir.join(SKILLS_DIR)])
        .iter()
        .filter(|loaded| loaded.origin != SkillOrigin::BuiltIn)
        .count();
    if own >= MAX_USER_SKILLS {
        return Err(refused(
            "En fazla 64 skill eklenebilir. Kullanmadıklarını kaldır.",
        ));
    }
    workspace
        .create_file(&target, &skill.bytes)
        .map(drop)
        .map_err(path_error)
}

/// Removes `SKILL.md`, and its folder if nothing else of the user's is in it.
fn uninstall(data_dir: &Path, name: &str) -> Result<(), CommandError> {
    let workspace = Workspace::open(data_dir).map_err(path_error)?;
    let resolve = |relative: &str| workspace.resolve(relative, Existence::MustExist);
    let file = resolve(&relative(name)).map_err(path_error)?;
    workspace.remove_file(&file).map_err(path_error)?;
    if let Ok(folder) = resolve(&format!("{SKILLS_DIR}/{name}")) {
        let _ = workspace.remove_empty_dir(&folder);
    }
    Ok(())
}

fn audited(
    audit: &AuditLog,
    tool: &str,
    target: &str,
    action: impl FnOnce() -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    audit
        .record(tool, target, Outcome::Requested)
        .map_err(|_| CommandError::unexpected())?;
    let result = action();
    let outcome = if result.is_ok() {
        Outcome::Done
    } else {
        Outcome::Failed
    };
    let _ = audit.record(tool, target, outcome);
    result
}

impl Bridge {
    fn skill_data_dir(&self) -> Result<PathBuf, CommandError> {
        self.data_dir.clone().ok_or_else(CommandError::unexpected)
    }

    pub async fn skills(&self) -> Result<SkillList, CommandError> {
        let data_dir = self.skill_data_dir()?;
        blocking(move || {
            let found = discover(&[data_dir.join(SKILLS_DIR)]);
            SkillList {
                skills: found
                    .iter()
                    .map(|loaded| SkillInfo {
                        name: loaded.skill.name.clone(),
                        description: loaded.skill.description.clone(),
                        source: match loaded.origin {
                            SkillOrigin::BuiltIn => "builtIn",
                            SkillOrigin::User { .. } => "user",
                        },
                        ignored_fields: loaded.skill.ignored_fields.clone(),
                    })
                    .collect(),
                problems: found.problems().iter().map(ToString::to_string).collect(),
            }
        })
        .await
    }

    /// `path` comes from the dialog, never from the interface.
    pub async fn skill_preview(&self, path: PathBuf) -> Result<SkillPreview, CommandError> {
        lock(&self.previewed).take();
        let data_dir = self.skill_data_dir()?;
        let (preview, kept) = blocking(move || {
            let bytes = read_file(&path)?;
            let Skill {
                name,
                description,
                body,
                ignored_fields,
            } = parse_skill(&bytes).map_err(|error| refused(&error.to_string()))?;
            let replaces = user_has(&data_dir, &name);
            let preview = SkillPreview {
                exists: replaces || is_built_in(&name),
                name: name.clone(),
                description,
                body,
                ignored_fields,
            };
            let kept = Previewed {
                name,
                bytes,
                replaces,
            };
            Ok::<_, CommandError>((preview, kept))
        })
        .await??;
        *lock(&self.previewed) = Some(kept);
        Ok(preview)
    }

    pub async fn skill_add(&self, name: String) -> Result<(), CommandError> {
        let skill = lock(&self.previewed)
            .take_if(|previewed| previewed.name == name)
            .ok_or_else(|| {
                CommandError::new("not_found", "Önce dosyayı seçip içeriğine bakmalısın.")
            })?;
        let data_dir = self.skill_data_dir()?;
        let audit = self.change_audit().await?;
        blocking(move || {
            if is_built_in(&skill.name) {
                return Err(refused(
                    "Bu adda hazır bir skill var. Kendi skill'ine başka bir ad ver.",
                ));
            }
            audited(&audit, "add_skill", &skill.name, || {
                install(&data_dir, &skill)
            })
        })
        .await??;
        self.reload_if_unused();
        Ok(())
    }

    pub async fn skill_remove(&self, name: String) -> Result<(), CommandError> {
        let unknown = || CommandError::new("not_found", "Bu adda bir skill bulunamadı.");
        validate_skill_name(&name).map_err(|_| unknown())?;
        let data_dir = self.skill_data_dir()?;
        let audit = self.change_audit().await?;
        blocking(move || {
            if is_built_in(&name) {
                return Err(refused("Programla gelen skill'ler kaldırılamaz."));
            }
            if !user_has(&data_dir, &name) {
                return Err(unknown());
            }
            audited(&audit, "remove_skill", &name, || {
                uninstall(&data_dir, &name)
            })
        })
        .await??;
        self.reload_if_unused();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
