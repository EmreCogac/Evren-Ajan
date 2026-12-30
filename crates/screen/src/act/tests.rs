use super::*;
use crate::tree::States;

fn element(depth: u8, role: Role, name: &str) -> Element {
    Element {
        depth,
        role,
        name: name.to_owned(),
        value: None,
        password: false,
        states: States::default(),
    }
}

fn snapshot(elements: Vec<Element>) -> Snapshot {
    Snapshot {
        elements,
        ..Snapshot::default()
    }
}

fn find(snapshot: &Snapshot, role: Role, name: &str) -> Result<Described, ActError> {
    describe(snapshot, role, |other| other == name)
}

#[test]
fn an_action_only_fits_its_kinds_of_element() {
    let write = Action::Write("x".to_owned());
    assert!(Action::Press.fits(Role::Button) && !Action::Press.fits(Role::Edit));
    assert!(Action::Tick.fits(Role::CheckBox) && !Action::Untick.fits(Role::Button));
    assert!(Action::Choose.fits(Role::RadioButton) && !Action::Choose.fits(Role::CheckBox));
    assert!(write.fits(Role::Edit) && !write.fits(Role::Button) && !write.fits(Role::Text));
}

#[test]
fn only_one_element_that_may_be_touched_is_described() {
    let mut password = element(1, Role::Edit, "Şifre");
    password.password = true;
    let mut disabled = element(1, Role::Button, "Kapalı");
    disabled.states.disabled = true;
    let long = "a".repeat(MAX_NAME_CHARS);
    let reading = snapshot(vec![
        element(0, Role::Window, "Pencere"),
        element(1, Role::Button, "Kaydet"),
        element(1, Role::Button, "Kaydet"),
        password,
        disabled,
        element(1, Role::Button, &long),
        element(1, Role::Button, "Tamam"),
    ]);

    for (role, name, error) in [
        (Role::Button, "Yok", ActError::Missing),
        (Role::Link, "Tamam", ActError::Missing),
        (Role::Button, "Kaydet", ActError::Ambiguous),
        (Role::Edit, "Şifre", ActError::Password),
        (Role::Button, "Kapalı", ActError::Disabled),
        (Role::Button, long.as_str(), ActError::Unsupported),
    ] {
        assert_eq!(find(&reading, role, name).err(), Some(error), "{name}");
    }
    let found = find(&reading, Role::Button, "Tamam").ok().unwrap();
    assert_eq!((found.position, found.depth), (6, 1));
}

#[test]
fn after_the_approval_the_same_element_in_the_same_place_is_picked() {
    let before = snapshot(vec![
        element(0, Role::Window, "p"),
        element(1, Role::Button, "Tamam"),
    ]);
    let wanted = find(&before, Role::Button, "Tamam").ok().unwrap();

    assert_eq!(pick(&before, true, &wanted), Ok(1));
    assert_eq!(pick(&before, false, &wanted), Err(ActError::TooLarge));
    // A frame before it does not count.
    let mut framed = before.clone();
    framed
        .elements
        .insert(1, element(1, Role::Group, "çerçeve"));
    assert_eq!(pick(&framed, true, &wanted), Ok(2));

    let mut moved = before.clone();
    moved.elements.insert(1, element(1, Role::Text, "uyarı"));
    let mut deeper = before.clone();
    deeper.elements[1].depth = 2;
    let mut renamed = before.clone();
    renamed.elements[1].name = "Sil".to_owned();
    // Looks the same, is not the same.
    let mut respelled = before.clone();
    respelled.elements[1].name = "Tam\u{200b}am".to_owned();
    for changed in [moved, deeper, renamed, respelled] {
        assert_eq!(pick(&changed, true, &wanted), Err(ActError::Missing));
    }
    for twin in ["Tamam", "Ta\u{200b}mam", " tamam ", "Tamam\u{202e}"] {
        let mut two = before.clone();
        two.elements.push(element(1, Role::Button, twin));
        assert_eq!(
            pick(&two, true, &wanted),
            Err(ActError::Ambiguous),
            "{twin:?}"
        );
    }
    let mut disabled = before.clone();
    disabled.elements[1].states.disabled = true;
    assert_eq!(pick(&disabled, true, &wanted), Err(ActError::Disabled));
    let mut password = before;
    password.elements[1].password = true;
    assert_eq!(pick(&password, true, &wanted), Err(ActError::Password));
}

#[test]
fn esc_or_a_moved_pointer_takes_over() {
    let start = (100, 100);
    assert!(!took_over(start, start, false));
    assert!(!took_over(start, (108, 92), false));
    assert!(took_over(start, start, true));
    for moved in [(109, 100), (100, 91), (-2000, 100)] {
        assert!(took_over(start, moved, false), "{moved:?}");
    }
}
