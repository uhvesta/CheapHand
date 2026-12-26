//! The list of models, which is there at once and put right a moment later.

use super::*;

fn list(ids: &[&str]) -> Vec<ModelInfo> {
    let one = |id: &&str| ModelInfo {
        id: (*id).into(),
        efforts: vec!["low".into(), "high".into()],
        ..ModelInfo::default()
    };
    ids.iter().map(one).collect()
}

impl T {
    fn models(&mut self, ids: &[&str], more: bool) {
        self.on(Event::Models {
            list: list(ids),
            failed: String::new(),
            more,
        });
    }

    fn fails(&mut self) {
        self.on(Event::Models {
            list: Vec::new(),
            failed: "No net.".into(),
            more: false,
        });
    }

    fn chosen(&self) -> (String, String) {
        let i = self.0.menu.as_ref().unwrap().chosen().unwrap();
        (i.label.clone(), i.level().to_owned())
    }
}

#[test]
fn the_known_models_show_at_once_and_are_put_right_in_place() {
    let mut t = T::new();
    let a = t.say("/model");
    assert_eq!(a[0].0, "session.models");
    assert_eq!(a[0].1["listing"], "twice");
    t.models(&["m1", "m2", "m3"], true);
    assert_eq!(t.labels(), ["m1", "m2", "m3"]);
    assert_eq!(t.0.flashed(), None);
    // What is being picked stays where it is, though others come before it.
    let m = t.0.menu.as_mut().unwrap();
    m.step(false);
    m.step(false);
    m.turn(false);
    let chosen = t.chosen();
    assert_eq!(chosen.0, "m3");
    t.models(&["m0", "m1", "new", "m3"], false);
    assert_eq!(t.labels(), ["m0", "m1", "new", "m3"]);
    assert_eq!(t.chosen(), chosen);
    // The next time it shows without a word of the server's.
    t.0.escape();
    t.0.command("model");
    assert_eq!(t.labels(), ["m0", "m1", "new", "m3"]);
    t.0.escape();
    t.models(&["m1"], true);
    t.models(&["m1", "m9"], false);
    assert!(t.0.menu.is_none(), "it was left by then");
    t.0.command("model");
    assert_eq!(t.labels(), ["m1", "m9"]);
    // Nor does it come back after a pick.
    t.asks();
    t.0.choose();
    assert_eq!(method(&t.asks()), ["session.model"]);
    t.models(&["m1", "m9"], false);
    assert!(t.0.menu.is_none());
}

#[test]
fn who_waits_for_the_first_list_sees_that() {
    let mut t = T::new();
    t.say("/model");
    t.models(&[], true);
    t.0.now += 20_000;
    assert!(t.0.flashed().unwrap().contains("Asking") && t.0.menu.is_none());
    t.models(&["m1"], false);
    assert_eq!((t.0.flashed(), t.labels()), (None, vec!["m1".to_owned()]));
}

#[test]
fn a_refresh_shows_the_models_once_they_are_new() {
    let mut t = T::new();
    t.say("/model");
    t.models(&["m1"], false);
    t.0.escape();
    let a = t.say("/model refresh");
    assert_eq!(a[0].0, "session.models");
    assert_eq!(a[0].1["listing"], "new");
    t.0.now += 20_000;
    assert!(t.0.flashed().unwrap().contains("Asking") && t.0.menu.is_none());
    t.models(&["m1", "m2"], false);
    assert_eq!(t.0.flashed(), None);
    assert_eq!(t.labels(), ["m1", "m2"]);
    t.0.escape();
    // Those that were there stay where it fails.
    t.say("/model refresh");
    t.fails();
    assert!(t.noted().contains("No net.") && t.0.menu.is_none());
    t.0.command("model");
    t.fails();
    assert_eq!(t.labels(), ["m1", "m2"]);
}

#[test]
fn a_refresh_is_offered_where_it_is_begun() {
    let mut t = T::new();
    t.0.typed("/model ", 7);
    assert!(t.0.menu.is_none() && t.0.takes().contains("refresh"));
    t.0.typed("/model r", 8);
    assert_eq!(t.labels(), ["refresh"]);
    t.0.choose();
    assert_eq!(t.asks()[0].1["listing"], "new");
    // A name is a name.
    let a = t.say("/model refresh-1");
    assert_eq!(
        (a[0].0.as_str(), &a[0].1["id"]),
        ("session.model", &json!("refresh-1"))
    );
}
