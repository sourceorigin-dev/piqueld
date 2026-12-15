use super::*;
use piqueld_core::api::{BuildState, BuiltOn};

impl ControllerHarness {
    /// Deploys `environment` again, building every Git source when
    /// `rebuild` is set, and waits for it to succeed.
    async fn redeploy(&self, environment: &EnvironmentId, rebuild: bool) {
        self.finish(&self.request_deploy(environment, None, rebuild).await)
            .await;
    }

    /// How many images the engine built.
    async fn image_builds(&self) -> u64 {
        self.docker.registry.lock().await.pulls["git-build"]
    }
}

#[tokio::test]
async fn a_deployment_reuses_the_image_of_an_unchanged_build_unless_it_rebuilds_or_the_image_is_gone()
 {
    let harness = ControllerHarness::new().await;
    let fixture = git_fixture::GitBuildFixture::new();
    let first = harness.deploy_git_build(&fixture).await;
    harness.finish(&first).await;
    let environment = &first.environment_id;
    assert_eq!(harness.image_builds().await, 1);

    harness.redeploy(environment, false).await;
    assert_eq!(harness.image_builds().await, 1);
    let builds = harness.builds(environment).await;
    let (reused, built) = (&builds[0], &builds[1]);
    for build in [built, reused] {
        let timeline = harness
            .applications()
            .timeline(&build.operation_id)
            .await
            .expect("timeline loads");
        let step = timeline
            .steps
            .iter()
            .find(|step| step.key.phase == piqueld_core::Phase::BuildGit)
            .expect("a Git build");
        assert_eq!(step.build_id, Some(build.id));
    }
    assert_eq!(reused.state, BuildState::Succeeded);
    assert_eq!(reused.reused_build, Some(built.id));
    assert_eq!(
        (built.reused_build, &reused.image_id),
        (None, &built.image_id)
    );
    assert_eq!(
        (built.built_on, reused.built_on),
        (Some(BuiltOn::Host), None)
    );
    let provenance = built
        .provenance
        .as_ref()
        .expect("the build records how it built");
    assert_eq!(
        (provenance.platform.as_str(), &provenance.builder),
        ("linux/amd64", &None)
    );
    assert_eq!(provenance.base_images.len(), 1);
    assert_eq!(reused.provenance, None);
    let output = harness
        .store
        .build_logs(reused.id, None, None)
        .await
        .expect("build logs succeeds");
    assert!(
        output
            .items
            .iter()
            .any(|chunk| chunk.text.contains(&format!("build #{}", built.id)))
    );

    harness.redeploy(environment, true).await;
    assert_eq!(harness.image_builds().await, 2);
    assert_eq!(harness.builds(environment).await[0].reused_build, None);

    harness.docker.local_images.lock().await.clear();
    harness.redeploy(environment, false).await;
    assert_eq!(harness.image_builds().await, 3);
    assert_eq!(harness.builds(environment).await[0].reused_build, None);
}

#[tokio::test]
async fn a_build_machine_image_runs_by_its_repository_digest_and_is_reused() {
    let repository = piqueld_core::build_machine::BuildRepository::try_from(
        "build.example.ts.net:5000/piqueld".to_owned(),
    )
    .expect("the build repository converts");
    let harness = ControllerHarness::with_docker(FakeDocker {
        build_repository: Some(repository),
        ..FakeDocker::default()
    })
    .await;
    let fixture = git_fixture::GitBuildFixture::new();
    let first = harness.deploy_git_build(&fixture).await;
    harness.finish(&first).await;
    let environment = &first.environment_id;
    let pushed = format!(
        "build.example.ts.net:5000/piqueld@sha256:{}",
        "b".repeat(64)
    );
    let built = harness.builds(environment).await.remove(0);
    assert_eq!(built.image_id.as_deref(), Some(pushed.as_str()));
    assert_eq!(built.built_on, Some(BuiltOn::BuildMachine));
    assert_eq!(
        built
            .provenance
            .as_ref()
            .and_then(|provenance| provenance.builder.as_ref())
            .map(ToString::to_string)
            .as_deref(),
        Some("tls://build.example.ts.net:1234")
    );
    let running = || async {
        harness
            .store
            .get(environment)
            .await
            .expect("the environment exists")
            .resolved
            .expect("the environment has a resolved target")
            .services[0]
            .image()
            .to_string()
    };
    assert_eq!(running().await, pushed);

    harness.redeploy(environment, false).await;
    assert_eq!(harness.image_builds().await, 1);
    assert_eq!(
        harness.builds(environment).await[0].reused_build,
        Some(built.id)
    );
    assert_eq!(running().await, pushed);
}
