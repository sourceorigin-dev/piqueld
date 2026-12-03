use super::*;

#[test]
fn a_build_repository_is_on_a_named_registry_without_a_tag() {
    let repository = BuildRepository::try_from("build.example.ts.net:5000/piqueld".to_owned())
        .expect("the build repository is valid");
    let digest = Sha256Digest::parse(format!("sha256:{}", "a".repeat(64)))
        .expect("the sha256 digest is valid");
    assert_eq!(
        repository.image(&digest).as_str(),
        format!("build.example.ts.net:5000/piqueld@{digest}")
    );
    assert_eq!(repository.registry(), "build.example.ts.net:5000");
    assert_eq!(repository.path(), "piqueld");
    assert_eq!(
        repository.digest_of(&repository.image(&digest)),
        Some(digest.clone())
    );
    for other in [
        "build.example.ts.net:5000/other",
        "build.example.ts.net:5000/piqueld/sub",
    ] {
        let other =
            BuildRepository::try_from(other.to_owned()).expect("the build repository is valid");
        assert_eq!(repository.digest_of(&other.image(&digest)), None);
    }
    for invalid in [
        "piqueld",
        "registry.example/piqueld:v1",
        "registry.example/Piqueld",
    ] {
        assert!(
            BuildRepository::try_from(invalid.to_owned()).is_err(),
            "{invalid}"
        );
    }
}
