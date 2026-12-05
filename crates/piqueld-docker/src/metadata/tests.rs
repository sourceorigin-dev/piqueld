use super::*;

#[test]
fn base_images_are_the_image_materials_pinned_to_their_digests_each_once() {
    let hex = |digit: char| digit.to_string().repeat(64);
    let metadata: BuildMetadata = serde_json::from_value(serde_json::json!({
        "containerimage.digest": format!("sha256:{}", hex('f')),
        "buildx.build.provenance": {"materials": [
            {"uri": "pkg:docker/docker/dockerfile@1", "digest": {"sha256": hex('a')}},
            {"uri": "pkg:docker/alpine@3.20?platform=linux%2Famd64", "digest": {"sha256": hex('b')}},
            {
                "uri": format!("pkg:docker/ghcr.io/team/app?digest=sha256:{}&platform=linux%2Famd64", hex('c')),
                "digest": {"sha256": hex('c')}
            },
            {"uri": "https://example.com/archive.tar.gz", "digest": {"sha256": hex('d')}},
            {"digest": {"sha256": hex('e')}},
            {"uri": "pkg:docker/alpine@3.20?platform=linux%2Farm64", "digest": {"sha256": hex('b')}},
            {"uri": "pkg:docker/busybox@1.36?platform=linux%2Famd64#rootfs", "digest": {"sha256": hex('1')}},
            {"uri": "PKG:docker/nginx@1.27", "digest": {"sha256": hex('2')}},
        ]}
    }))
    .expect("the metadata decodes");
    assert_eq!(
        metadata
            .base_images()
            .iter()
            .map(RepositoryDigest::as_str)
            .collect::<Vec<_>>(),
        [
            format!("docker/dockerfile:1@sha256:{}", hex('a')),
            format!("alpine:3.20@sha256:{}", hex('b')),
            format!("ghcr.io/team/app@sha256:{}", hex('c')),
            format!("busybox:1.36@sha256:{}", hex('1')),
        ]
    );
}

#[test]
fn a_multi_platform_build_names_its_base_images_under_its_platform() {
    let hex = "a".repeat(64);
    let metadata: BuildMetadata = serde_json::from_value(serde_json::json!({
        "containerimage.digest": format!("sha256:{}", "f".repeat(64)),
        "buildx.build.provenance/linux/amd64": {"materials": [
            {"uri": "pkg:docker/alpine@3.20?platform=linux%2Famd64", "digest": {"sha256": hex}},
        ]}
    }))
    .expect("the metadata decodes");
    assert_eq!(
        metadata
            .base_images()
            .iter()
            .map(RepositoryDigest::as_str)
            .collect::<Vec<_>>(),
        [format!("alpine:3.20@sha256:{hex}")]
    );
}

#[test]
fn a_build_without_provenance_has_no_base_images() {
    let metadata: BuildMetadata = serde_json::from_value(serde_json::json!({
        "containerimage.digest": format!("sha256:{}", "f".repeat(64)),
    }))
    .expect("the metadata decodes");
    assert_eq!(metadata.base_images(), []);
}

#[test]
fn provenance_that_does_not_decode_records_no_base_images() {
    let metadata: BuildMetadata = serde_json::from_value(serde_json::json!({
        "containerimage.digest": format!("sha256:{}", "f".repeat(64)),
        "buildx.build.provenance": {"materials": "nope"},
    }))
    .expect("the metadata decodes");
    assert_eq!(metadata.base_images(), []);
}
