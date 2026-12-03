use super::*;

#[test]
fn a_draft_saves_limits_in_their_units_and_empty_ones_as_none() {
    let mut draft = MachineDraft::new(None);
    assert!(draft.previews && draft.alert && !draft.existing);
    draft.name = "nixosbtw".into();
    draft.docker = " tcp://nixosbtw:2375 ".into();
    draft.memory_mib = "2048".into();
    draft.max_previews = "5".into();
    draft.priority = "10".into();
    let (name, settings) = draft.request().expect("a valid draft");
    assert_eq!(name.as_str(), "nixosbtw");
    let capacity = settings.previews.clone().expect("runs previews");
    assert_eq!(capacity.memory_bytes, Some(2048 * 1024 * 1024));
    assert_eq!((capacity.cpu_millis, capacity.previews), (None, Some(5)));
    assert_eq!(settings.priority, 10);

    let machine = Machine {
        name,
        settings,
        created_at_ms: 0,
        updated_at_ms: 0,
    };
    let reloaded = MachineDraft::new(Some(&machine));
    assert!(reloaded.existing);
    assert_eq!(reloaded.memory_mib, "2048");
    assert_eq!(reloaded.request().expect("valid").1, machine.settings);
}

#[test]
fn a_draft_says_what_it_cant_save() {
    let draft = |change: fn(&mut MachineDraft)| {
        let mut draft = MachineDraft::new(None);
        draft.name = "nixosbtw".into();
        draft.docker = "tcp://nixosbtw:2375".into();
        change(&mut draft);
        draft.request()
    };
    draft(|draft| draft.name = "Nixos".into()).expect_err("an upper-case name is invalid");
    draft(|draft| draft.docker = "nixosbtw:2375".into()).expect_err("an endpoint needs tcp://");
    draft(|draft| draft.cpu_millis = "lots".into()).expect_err("a limit is a number");
    draft(|draft| draft.priority = "70000".into()).expect_err("a priority fits in u16");
    let host = draft(|draft| {
        draft.name = "host".into();
        draft.docker = String::new();
    })
    .expect("the host saves");
    assert!(!host.1.alert);
}
