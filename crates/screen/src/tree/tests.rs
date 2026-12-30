use std::{cell::RefCell, rc::Rc, time::Duration};

use super::*;

/// What was asked of which element.
type Calls = Rc<RefCell<Vec<(String, &'static str)>>>;

#[derive(Clone)]
struct Fake {
    id: String,
    process: Option<u32>,
    password: Option<bool>,
    role: Role,
    name: String,
    value: Option<String>,
    states: States,
    children: Vec<Fake>,
    calls: Calls,
}

impl Fake {
    fn new(calls: &Calls, role: Role, name: &str) -> Self {
        Self {
            id: name.to_owned(),
            process: Some(1),
            password: Some(false),
            role,
            name: name.to_owned(),
            value: None,
            states: States::default(),
            children: Vec::new(),
            calls: Rc::clone(calls),
        }
    }

    fn value_of(mut self, value: &str) -> Self {
        self.value = Some(value.to_owned());
        self
    }

    fn with(mut self, children: Vec<Fake>) -> Self {
        self.children = children;
        self
    }

    fn log(&self, what: &'static str) {
        self.calls.borrow_mut().push((self.id.clone(), what));
    }
}

impl Node for Fake {
    fn process_id(&self) -> Option<u32> {
        self.process
    }

    fn is_password(&self) -> Option<bool> {
        self.log("is_password");
        self.password
    }

    fn role(&self) -> Role {
        self.role
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn value(&self, max_chars: usize) -> Option<String> {
        self.log("value");
        self.value
            .as_ref()
            .map(|v| v.chars().take(max_chars).collect())
    }

    fn states(&self) -> States {
        self.log("states");
        self.states.clone()
    }

    fn children(&self, max: usize) -> Vec<Self> {
        self.log("children");
        self.children.iter().take(max).cloned().collect()
    }
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn read(root: &Fake) -> Snapshot {
    let snapshot = walk(root, 1, soon());
    assert!(snapshot.is_within_limits());
    snapshot
}

#[test]
fn nothing_is_asked_of_a_password_box() {
    let calls = Calls::default();
    let inner = Fake::new(&calls, Role::Text, "gizli-iç");
    let mut password = Fake::new(&calls, Role::Edit, "Şifre")
        .value_of("Sifre123")
        .with(vec![inner]);
    password.password = Some(true);
    let mut unknown = Fake::new(&calls, Role::Edit, "Bilinmeyen").value_of("Sifre456");
    unknown.password = None;
    let root = Fake::new(&calls, Role::Window, "Pencere").with(vec![password, unknown]);

    let snapshot = read(&root);

    for id in ["Şifre", "Bilinmeyen"] {
        let asked: Vec<_> = calls
            .borrow()
            .iter()
            .filter(|(of, _)| of == id)
            .map(|(_, what)| *what)
            .collect();
        assert_eq!(asked, ["is_password"], "{id}");
    }
    assert!(!calls.borrow().iter().any(|(of, _)| of == "gizli-iç"));
    assert_eq!(snapshot.elements.len(), 3);
    assert!(
        snapshot.elements[1..]
            .iter()
            .all(|e| e.password && e.value.is_none())
    );
}

#[test]
fn password_is_asked_before_anything_else() {
    let calls = Calls::default();
    let root = Fake::new(&calls, Role::Edit, "Ad").value_of("Ayşe");
    read(&root);
    assert_eq!(calls.borrow()[0].1, "is_password");
}

#[test]
fn equal_names_stay_two_elements_and_values_are_kept() {
    let calls = Calls::default();
    let root = Fake::new(&calls, Role::Window, "Pencere").with(vec![
        Fake::new(&calls, Role::Button, "Kaydet"),
        Fake::new(&calls, Role::Button, "Kaydet"),
        Fake::new(&calls, Role::Cell, "Ad Satır 1").value_of("Kayıt 2"),
        Fake::new(&calls, Role::Group, ""),
    ]);
    let snapshot = read(&root);
    let names: Vec<_> = snapshot.elements.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Pencere", "Kaydet", "Kaydet", "Ad Satır 1"]);
    assert_eq!(snapshot.elements[3].value.as_deref(), Some("Kayıt 2"));
    assert!(!snapshot.cut && !snapshot.foreign);
}

#[test]
fn drawn_passwords_are_left_out() {
    let calls = Calls::default();
    let root = Fake::new(&calls, Role::Window, "Pencere").with(vec![
        Fake::new(&calls, Role::Edit, "bir").value_of("●●●●●●"),
        Fake::new(&calls, Role::Edit, "iki").value_of("********"),
        Fake::new(&calls, Role::Edit, "üç").value_of("• • •"),
        Fake::new(&calls, Role::Text, "●●●●"),
        Fake::new(&calls, Role::Button, "..."),
        Fake::new(&calls, Role::Edit, "dört").value_of("3*4"),
    ]);
    let snapshot = read(&root);
    let values: Vec<_> = snapshot
        .elements
        .iter()
        .filter_map(|e| e.value.as_deref())
        .collect();
    assert_eq!(values, ["3*4"]);
    assert_eq!(snapshot.elements[4].name, "");
    assert_eq!(snapshot.elements[5].name, "...");
}

#[test]
fn another_programs_part_is_not_entered() {
    let calls = Calls::default();
    let inside = Fake::new(&calls, Role::Text, "web sayfası");
    let mut embedded = Fake::new(&calls, Role::Group, "görünüm").with(vec![inside]);
    embedded.process = Some(2);
    let mut silent = Fake::new(&calls, Role::Text, "sahipsiz");
    silent.process = None;
    let root = Fake::new(&calls, Role::Window, "Pencere").with(vec![embedded, silent]);

    let snapshot = read(&root);

    assert_eq!(snapshot.elements.len(), 1);
    assert!(snapshot.foreign);
}

#[test]
fn long_values_many_elements_and_deep_trees_are_cut() {
    let calls = Calls::default();
    let long = "ş".repeat(MAX_VALUE_CHARS + 10);
    let root = Fake::new(&calls, Role::Edit, "uzun").value_of(&long);
    let snapshot = read(&root);
    assert!(snapshot.cut);
    let kept = snapshot.elements[0].value.as_ref().unwrap();
    assert_eq!(kept.chars().count(), MAX_VALUE_CHARS);

    let many = (0..MAX_VISITED + 10)
        .map(|i| Fake::new(&calls, Role::Text, &format!("t{i}")))
        .collect();
    let snapshot = read(&Fake::new(&calls, Role::Window, "p").with(many));
    assert!(snapshot.cut);
    assert_eq!(snapshot.elements.len(), MAX_ELEMENTS);

    let mut deep = Fake::new(&calls, Role::Text, "dip");
    for _ in 0..MAX_DEPTH + 5 {
        deep = Fake::new(&calls, Role::Window, "k").with(vec![deep]);
    }
    let snapshot = read(&deep);
    assert!(snapshot.cut);
    assert_eq!(snapshot.elements.len(), MAX_DEPTH + 1);

    let big = (0..100)
        .map(|i| Fake::new(&calls, Role::Edit, &format!("e{i}")).value_of(&"ğ".repeat(3000)))
        .collect();
    let snapshot = read(&Fake::new(&calls, Role::Window, "p").with(big));
    assert!(snapshot.cut);
    assert!(snapshot.elements.len() < 20);
}

#[test]
fn a_passed_deadline_gives_a_partial_answer() {
    let calls = Calls::default();
    let root = Fake::new(&calls, Role::Window, "Pencere");
    let snapshot = walk(&root, 1, Instant::now());
    assert!(snapshot.cut && snapshot.elements.is_empty());
}

#[test]
fn what_a_walk_cannot_produce_is_not_within_limits() {
    let element = |password, name: &str, value: Option<&str>| Element {
        depth: 0,
        role: Role::Edit,
        name: name.to_owned(),
        value: value.map(str::to_owned),
        password,
        states: States::default(),
    };
    let of = |element| Snapshot {
        elements: vec![element],
        ..Snapshot::default()
    };
    assert!(of(element(false, "a", Some("b"))).is_within_limits());
    assert!(!of(element(true, "a", Some("b"))).is_within_limits());
    assert!(!of(element(false, "a", Some("●●●"))).is_within_limits());
    assert!(!of(element(false, &"a".repeat(MAX_NAME_CHARS + 1), None)).is_within_limits());
    let mut deep = element(false, "a", None);
    deep.depth = MAX_DEPTH as u8 + 1;
    assert!(!of(deep).is_within_limits());
    let many = Snapshot {
        elements: vec![element(false, "a", None); MAX_ELEMENTS + 1],
        ..Snapshot::default()
    };
    assert!(!many.is_within_limits());
}

#[test]
fn a_walk_says_when_it_did_not_see_everything() {
    let calls = Calls::default();
    let later = || Instant::now() + Duration::from_secs(60);
    let boxes = |count: usize, chars: usize| {
        let text = "a".repeat(chars);
        let boxes = (0..count)
            .map(|i| Fake::new(&calls, Role::Edit, &format!("e{i}")).value_of(&text))
            .collect();
        Fake::new(&calls, Role::Window, "p").with(boxes)
    };
    let complete = |root: &Fake| walk_with(root, 1, later(), &mut |_| {}).1;

    // One long content is clipped; the budget for the window is not used up.
    let (snapshot, seen) = walk_with(&boxes(2, MAX_VALUE_CHARS + 5), 1, later(), &mut |_| {});
    assert!(seen && snapshot.cut);
    assert!(!complete(&boxes(30, MAX_VALUE_CHARS)));

    let mut kept = Vec::new();
    let root = boxes(3, 5);
    let (snapshot, seen) = walk_with(&root, 1, later(), &mut |node: &Fake| {
        kept.push(node.name.clone());
    });
    assert!(seen);
    assert!(snapshot.elements.iter().map(|e| &e.name).eq(kept.iter()));

    let many = (0..MAX_VISITED + 10)
        .map(|i| Fake::new(&calls, Role::Text, &format!("t{i}")))
        .collect();
    assert!(!complete(&Fake::new(&calls, Role::Window, "p").with(many)));
}
