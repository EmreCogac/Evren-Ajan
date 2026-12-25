//! Lists the built-in skills (`skills/<name>/SKILL.md` of the repository) so
//! that they are compiled into the program.

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let skills = manifest.join("../../skills");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", skills.display());

    let mut found: Vec<(String, String)> = fs::read_dir(&skills)
        .expect("the skills folder of the repository")
        .filter_map(|entry| {
            let entry = entry.expect("a readable skills folder");
            let file = entry.path().join("SKILL.md");
            let name = entry.file_name().into_string().expect("a UTF-8 skill name");
            let file = file.to_str().expect("a UTF-8 repository path").to_owned();
            entry
                .path()
                .join("SKILL.md")
                .is_file()
                .then_some((name, file))
        })
        .collect();
    found.sort();

    let list: String = found
        .iter()
        .map(|(name, file)| format!("({name:?}, include_bytes!({file:?})),"))
        .collect();
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("set by cargo"));
    fs::write(out.join("builtin_skills.rs"), format!("&[{list}]"))
        .expect("a writable output folder");
}
