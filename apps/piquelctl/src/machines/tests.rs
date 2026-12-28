use super::*;
use clap::Parser;

#[derive(Debug, Parser)]
struct Cli {
    #[command(flatten)]
    set: SetArgs,
}

fn set(args: &[&str]) -> SetArgs {
    Cli::try_parse_from(std::iter::once("set").chain(args.iter().copied()))
        .expect("the arguments parse")
        .set
}

#[test]
fn set_changes_only_the_options_given() {
    let added = set(&[
        "nixosbtw",
        "--docker",
        "tcp://nixosbtw:2375",
        "--previews",
        "--max-previews",
        "5",
    ])
    .apply(None)
    .expect("a new machine");
    assert!(added.alert);
    assert_eq!(added.state, MachineState::Active);
    assert_eq!(
        added
            .previews
            .as_ref()
            .and_then(|capacity| capacity.previews),
        Some(5)
    );
    assert_eq!(
        added
            .previews
            .as_ref()
            .and_then(|capacity| capacity.cpu_millis),
        None
    );

    let changed = set(&[
        "nixosbtw",
        "--alert",
        "false",
        "--max-previews",
        "none",
        "--priority",
        "10",
    ])
    .apply(Some(added.clone()))
    .expect("a changed machine");
    assert_eq!(changed.docker, added.docker);
    assert!(!changed.alert);
    assert_eq!(changed.priority, 10);
    assert_eq!(changed.previews, Some(PreviewCapacity::default()));

    let without = set(&["nixosbtw", "--no-previews"])
        .apply(Some(changed))
        .expect("valid");
    assert_eq!(without.previews, None);
    set(&["nixosbtw", "--docker", "nixosbtw:2375"])
        .apply(None)
        .expect_err("an endpoint needs tcp://");
    Cli::try_parse_from(["set", "nixosbtw", "--state", "off"]).expect_err("no such state");
}
