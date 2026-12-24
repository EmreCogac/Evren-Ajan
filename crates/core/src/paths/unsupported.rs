//! Hosts without a handle-relative, link-refusing open: no workspace can be
//! opened, and there is no fallback to absolute paths.

use std::{fs::File, path::Path};

use super::{DirEntry, EntryKind, FileAccess, PathError};

pub(super) struct Root;

pub(super) struct Directory;

impl Root {
    pub(super) fn open(_root: &Path) -> Result<Self, PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn lookup(&self, _names: &[&str]) -> Result<Option<EntryKind>, PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn open_file(
        &self,
        _names: &[&str],
        _access: FileAccess,
    ) -> Result<File, PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn create_dir(&self, _names: &[&str]) -> Result<bool, PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn create_new(&self, _parents: &[&str], _name: &str) -> Result<File, PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn replace(
        &self,
        _parents: &[&str],
        _name: &str,
        _content: &[u8],
    ) -> Result<(), PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn remove_file(&self, _parents: &[&str], _name: &str) -> Result<(), PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn remove_dir(&self, _parents: &[&str], _name: &str) -> Result<(), PathError> {
        Err(PathError::Unsupported)
    }

    pub(super) fn open_dir(&self, _names: &[&str]) -> Result<Directory, PathError> {
        Err(PathError::Unsupported)
    }
}

impl Directory {
    pub(super) fn entries(&self) -> Result<Vec<DirEntry>, PathError> {
        Err(PathError::Unsupported)
    }
}
