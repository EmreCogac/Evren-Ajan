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

/// Looks every 50 ms until the wait is over.
fn waited(look: impl Fn(u64) -> (Option<(i32, i32)>, bool)) -> (Rest, u64) {
    waited_with_keys(look, |_| false)
}

fn waited_with_keys(
    look: impl Fn(u64) -> (Option<(i32, i32)>, bool),
    held: impl Fn(u64) -> bool,
) -> (Rest, u64) {
    let mut still = None;
    for ms in (0..=10_000).step_by(50) {
        let (now, escape) = look(ms);
        let elapsed = Duration::from_millis(ms);
        let said = rest(&mut still, now, escape, held(ms), elapsed);
        if said != Rest::Moving {
            return (said, ms);
        }
    }
    panic!("the wait never ended");
}

#[test]
fn a_resting_pointer_lets_the_action_begin() {
    let at_once = waited(|_| (Some((10, 10)), false));
    assert_eq!(at_once, (Rest::At((10, 10)), 300));
    // Trembling within the slack is resting.
    let trembling = waited(|ms| (Some((10 + (ms / 50 % 2) as i32 * 8, 10)), false));
    assert_eq!(trembling.1, 300);
    let settles = waited(|ms| (Some((ms.min(600) as i32, 0)), false));
    assert_eq!(settles, (Rest::At((600, 0)), 900));
    let late = waited(|ms| (Some((ms.min(1700) as i32, 0)), false));
    assert_eq!(late, (Rest::At((1700, 0)), 2000));
}

#[test]
fn a_pointer_that_never_rests_stops_the_action() {
    assert_eq!(
        waited(|ms| (Some((ms as i32, 0)), false)),
        (Rest::Stop, 2000)
    );
    // A slow drift adds up.
    assert_eq!(
        waited(|ms| (Some((0, (ms / 25) as i32)), false)),
        (Rest::Stop, 2000)
    );
}

#[test]
fn escape_or_an_unreadable_pointer_stops_the_wait_at_once() {
    assert_eq!(waited(|ms| (Some((0, 0)), ms == 100)), (Rest::Stop, 100));
    assert_eq!(waited(|_| (Some((0, 0)), true)), (Rest::Stop, 0));
    assert_eq!(
        waited(|ms| ((ms < 150).then_some((0, 0)), false)),
        (Rest::Stop, 150)
    );
    assert_eq!(waited(|_| (None, false)), (Rest::Stop, 0));
}

#[test]
fn a_held_key_delays_the_rest_until_it_is_released() {
    let resting = |_| (Some((10, 10)), false);
    let released = waited_with_keys(resting, |ms| ms < 500);
    assert_eq!(released, (Rest::At((10, 10)), 800));
    // Pressed again before the rest is over: it begins anew.
    let again = waited_with_keys(resting, |ms| ms == 200);
    assert_eq!(again, (Rest::At((10, 10)), 550));
}

#[test]
fn a_key_held_too_long_stops_the_action() {
    let resting = |_| (Some((10, 10)), false);
    assert_eq!(waited_with_keys(resting, |_| true), (Rest::Stop, 2000));
    // Released too late to rest within the limit.
    assert_eq!(
        waited_with_keys(resting, |ms| ms < 1900),
        (Rest::Stop, 2000)
    );
}

/// A form on one record: what it holds, and a clock as plain text and in the
/// status bar.
fn form(name: &str, note: &str, ticked: bool, clock: &str, secret: &str) -> Snapshot {
    let mut holder = element(1, Role::Edit, "Ad");
    holder.value = Some(name.to_owned());
    let mut field = element(1, Role::Edit, "Not");
    field.value = Some(note.to_owned());
    let mut urgent = element(1, Role::CheckBox, "Acil");
    urgent.states.checked = Some(ticked);
    let mut password = element(1, Role::Edit, "Şifre");
    password.password = true;
    // A reading never holds it; it would not count if one did.
    password.value = Some(secret.to_owned());
    snapshot(vec![
        element(0, Role::Window, "Kayıt"),
        holder,
        field,
        urgent,
        password,
        element(1, Role::Button, "Kaydet"),
        element(1, Role::Text, clock),
        element(1, Role::StatusBar, "Durum"),
        element(2, Role::Edit, clock),
    ])
}

#[test]
fn another_record_under_the_same_title_and_buttons_is_noticed() {
    let target = find(&form("", "", false, "", ""), Role::Button, "Kaydet")
        .ok()
        .unwrap();
    let digest = |s: &Snapshot| record_digest(s, "Evrak kaydı", &target);
    let asked = digest(&form("Deneme Bir", "eski", false, "10:00:01", "a"));

    let same = |s: Snapshot| digest(&s) == asked;
    assert!(same(form("Deneme Bir", "eski", false, "10:00:59", "a")));
    assert!(same(form("Deneme Bir", "eski", false, "10:00:01", "b")));
    assert!(!same(form("Deneme İki", "eski", false, "10:00:01", "a")));
    // The field about to be written to held something else.
    assert!(!same(form("Deneme Bir", "başka", false, "10:00:01", "a")));
    assert!(!same(form("Deneme Bir", "eski", true, "10:00:01", "a")));

    let mut list = form("Deneme Bir", "eski", false, "10:00:01", "a");
    list.elements.push(element(1, Role::ListItem, "Dosya 1"));
    let first = digest(&list);
    assert_ne!(first, asked);
    list.elements.last_mut().unwrap().states.selected = true;
    assert_ne!(digest(&list), first);
}

#[test]
fn plain_text_counts_only_when_the_question_quotes_it() {
    let shown = |text: &str| {
        snapshot(vec![
            element(0, Role::Window, "p"),
            element(1, Role::Button, "Sil: Deneme"),
            element(1, Role::Text, text),
        ])
    };
    let target = find(&shown(""), Role::Button, "Sil: Deneme").ok().unwrap();
    let digest = |text: &str| record_digest(&shown(text), "Evrak 2041", &target);

    assert_eq!(digest("10:00"), digest("10:01"));
    assert_ne!(digest("2041"), digest("2042"));
    assert_ne!(digest("Deneme"), digest("Başka"));
}

/// What `confirmed` answers when the looks give `seen` one by one, and then its
/// last again, with the number of looks it took.
fn after(action: &Action, seen: &[Option<bool>]) -> (Result<Done, ActError>, usize) {
    let mut looks = 0;
    let answer = confirmed(
        action,
        || {
            let seen = seen[looks.min(seen.len() - 1)];
            looks += 1;
            seen.map(Shown::Selected)
        },
        || {},
    );
    (answer, looks)
}

#[test]
fn a_result_is_looked_for_a_few_times_and_never_assumed() {
    let choose = Action::Choose;
    assert_eq!(after(&choose, &[Some(true)]), (Ok(Done::Confirmed), 1));
    assert_eq!(
        after(&choose, &[Some(false), None, Some(true)]),
        (Ok(Done::Confirmed), 3)
    );
    for never in [Some(false), None] {
        assert_eq!(after(&choose, &[never]), (Err(ActError::NotShown), 10));
    }
}

#[test]
fn what_an_element_shows_is_compared_with_what_was_asked() {
    let is =
        |action: &Action, shown: Shown| confirmed(action, || Some(shown.clone()), || {}).is_ok();
    assert!(is(&Action::Tick, Shown::Checked(Some(true))));
    assert!(is(&Action::Untick, Shown::Checked(Some(false))));
    for other in [Some(false), None] {
        assert!(!is(&Action::Tick, Shown::Checked(other)));
    }
    assert!(!is(&Action::Untick, Shown::Checked(None)));

    let write = Action::Write("bir\niki".to_owned());
    let value = |v: &str| Shown::Value(v.to_owned());
    for same in ["bir\niki", "bir\r\niki", "bir\riki", " bir\r\niki\r\n"] {
        assert!(is(&write, value(same)), "{same:?}");
    }
    for other in ["", "bir", "biriki", "BİR\niki", "eski"] {
        assert!(!is(&write, value(other)), "{other:?}");
    }
    assert!(is(&Action::Write(String::new()), value("")));
    // Nothing a press does can be seen here.
    assert!(!is(&Action::Press, Shown::Selected(true)));
}
