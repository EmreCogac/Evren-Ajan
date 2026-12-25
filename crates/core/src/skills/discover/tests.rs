use std::{
    process,
    sync::atomic::{AtomicU32, Ordering},
};

use super::*;

struct Scratch {
    base: PathBuf,
    links: Vec<PathBuf>,
}

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "evren-skills-test-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("a")).unwrap();
        Self {
            base,
            links: Vec::new(),
        }
    }

    fn folder(&self) -> PathBuf {
        self.base.join("a")
    }

    fn write(&self, relative: &str, content: &[u8]) {
        let path = self.base.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn skill(&self, folder: &str, name: &str) {
        self.write(&format!("{folder}/{name}/SKILL.md"), &text(name, folder));
    }

    /// A symbolic link on Unix, a junction on Windows (which needs no rights).
    fn dir_link(&mut self, link: &str, target: &str) {
        // `mklink` reads a `/` in a path as the start of a switch.
        let native = |path: &str| {
            path.split('/')
                .fold(self.base.clone(), |all, part| all.join(part))
        };
        let (link, target) = (native(link), native(target));
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, &link).unwrap();
        #[cfg(windows)]
        {
            let status = process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([&link, &target])
                .stdout(process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
        }
        self.links.push(link);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for link in &self.links {
            let _ = fs::remove_dir(link).or_else(|_| fs::remove_file(link));
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn text(name: &str, description: &str) -> Vec<u8> {
    format!("---\nname: {name}\ndescription: {description}\n---\nyönerge\n").into_bytes()
}

fn names(set: &SkillSet) -> Vec<&str> {
    set.iter()
        .map(|loaded| loaded.skill.name.as_str())
        .collect()
}

fn problems(set: &SkillSet) -> Vec<(Option<&str>, ProblemReason)> {
    set.problems()
        .iter()
        .map(|problem| (problem.entry.as_deref(), problem.reason))
        .collect()
}

fn scan_only(scratch: &Scratch) -> SkillSet {
    discover_with(&[], &[scratch.folder()])
}

#[test]
fn every_built_in_skill_loads() {
    let set = discover(&[]);
    assert_eq!(problems(&set), []);
    assert_eq!(set.iter().len(), BUILT_IN.len());
    for loaded in set.iter() {
        assert_eq!(loaded.skill.ignored_fields, Vec::<String>::new());
    }
}

#[test]
fn loads_in_name_order_and_never_replaces_an_equal_name() {
    let scratch = Scratch::new();
    for (folder, name) in [
        ("a", "zeytin"),
        ("a", "dilekce"),
        ("a", "hazir"),
        ("b", "dilekce"),
    ] {
        scratch.skill(folder, name);
    }
    scratch.skill("b", "ana");
    let built_in = text("hazir", "yerleşik");
    let folders = [
        scratch.folder(),
        scratch.base.join("yok"),
        scratch.base.join("b"),
    ];
    let set = discover_with(&[("hazir", &built_in)], &folders);

    assert_eq!(names(&set), ["ana", "dilekce", "hazir", "zeytin"]);
    let hazir = set.get("hazir").unwrap();
    assert_eq!(hazir.origin, SkillOrigin::BuiltIn);
    assert_eq!(hazir.skill.description, "yerleşik");
    assert_eq!(set.get("dilekce").unwrap().skill.description, "a");
    assert_eq!(
        set.get("ana").unwrap().origin,
        SkillOrigin::User { folder: 2 }
    );
    assert_eq!(
        problems(&set),
        [
            (Some("hazir"), ProblemReason::BuiltInName),
            (Some("dilekce"), ProblemReason::DuplicateName),
        ]
    );
    assert!(set.get("../a/zeytin").is_none());
}

#[test]
fn a_broken_skill_does_not_hide_the_others() {
    let scratch = Scratch::new();
    scratch.skill("a", "iyi");
    scratch.write("a/bozuk/SKILL.md", b"ad yok");
    scratch.write("a/bos/not.md", b"x");
    scratch.write("a/kucuk/skill.md", &text("kucuk", "x"));
    scratch.write("a/klasor/SKILL.md/x", b"x");
    scratch.write("a/farkli/SKILL.md", &text("iyi", "x"));
    scratch.write("a/buyuk/SKILL.md", &vec![b'x'; MAX_SKILL_BYTES * 2]);
    scratch.write("a/OKU.txt", b"x");
    scratch.write("a/.gizli/SKILL.md", b"x");

    let set = scan_only(&scratch);
    assert_eq!(names(&set), ["iyi"]);
    assert_eq!(
        problems(&set),
        [
            (Some("bos"), ProblemReason::NoSkillFile),
            (
                Some("bozuk"),
                ProblemReason::Invalid(SkillError::NoFrontMatter)
            ),
            (Some("buyuk"), ProblemReason::Invalid(SkillError::TooLarge)),
            (Some("farkli"), ProblemReason::NameDiffers),
            (Some("klasor"), ProblemReason::Path(PathError::SpecialFile)),
            (Some("kucuk"), ProblemReason::NoSkillFile),
        ]
    );
}

#[test]
fn links_that_lead_elsewhere_are_refused() {
    let mut scratch = Scratch::new();
    scratch.skill("disari", "kacak");
    scratch.skill("a", "iyi");
    scratch.dir_link("a/kacak", "disari/kacak");
    fs::create_dir_all(scratch.base.join("a/ara")).unwrap();
    scratch.dir_link("a/ara/SKILL.md", "disari");

    let set = scan_only(&scratch);
    assert_eq!(names(&set), ["iyi"]);
    let refused = ProblemReason::Path(PathError::LinkNotAllowed);
    assert_eq!(
        problems(&set),
        [(Some("ara"), refused), (Some("kacak"), refused)]
    );
}

#[test]
fn a_hard_linked_skill_file_is_refused() {
    let scratch = Scratch::new();
    scratch.write("disari.md", &text("bagli", "x"));
    fs::create_dir_all(scratch.base.join("a/bagli")).unwrap();
    fs::hard_link(
        scratch.base.join("disari.md"),
        scratch.base.join("a/bagli/SKILL.md"),
    )
    .unwrap();

    let set = scan_only(&scratch);
    assert_eq!(names(&set), Vec::<&str>::new());
    assert_eq!(
        problems(&set),
        [(Some("bagli"), ProblemReason::Path(PathError::HardLink))]
    );
}

#[test]
fn limits_the_number_of_entries_and_skills() {
    let scratch = Scratch::new();
    for index in 0..=MAX_USER_SKILLS {
        scratch.skill("a", &format!("s{index:03}"));
    }
    let set = scan_only(&scratch);
    assert_eq!(set.iter().len(), MAX_USER_SKILLS);
    assert_eq!(
        problems(&set),
        [(Some("s064"), ProblemReason::TooManySkills)]
    );

    for index in 0..MAX_FOLDER_ENTRIES {
        scratch.write(&format!("a/d{index}"), b"");
    }
    let set = scan_only(&scratch);
    assert_eq!(set.iter().len(), 0);
    assert_eq!(problems(&set), [(None, ProblemReason::TooManyEntries)]);
}

#[test]
fn a_skills_folder_that_is_a_file_is_reported_in_turkish() {
    let scratch = Scratch::new();
    scratch.write("dosya", b"x");
    let set = discover_with(&[], &[scratch.base.join("dosya")]);
    let [problem] = set.problems() else {
        panic!("one problem expected");
    };
    assert!(problem.to_string().starts_with("Skill klasörü: "));
}
