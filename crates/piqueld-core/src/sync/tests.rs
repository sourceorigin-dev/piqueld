use super::*;
use crate::manifest::GitRepository;
use crate::{ApplicationId, TrackedBranch};
use crate::{EnvironmentId, EnvironmentKind, EnvironmentName, EnvironmentSource};

#[test]
fn short_commit_keeps_twelve_characters() {
    assert_eq!(short_commit("0123456789abcdef"), "0123456789ab");
    assert_eq!(short_commit("abc"), "abc");
    assert_eq!(short_commit(&"é".repeat(13)), "é".repeat(12));
}

fn view(commit: Option<&str>, sync: bool, synced: bool) -> EnvironmentView {
    EnvironmentView {
        id: EnvironmentId::parse("env-0000000001").expect("the environment id is valid"),
        application_id: ApplicationId::parse("app-0000000001")
            .expect("the application id is valid"),
        name: EnvironmentName::default_name(),
        source: EnvironmentSource::Branch(
            TrackedBranch::new("main".into(), commit.map(Into::into))
                .expect("the tracked branch is valid"),
        ),
        kind: EnvironmentKind::Environment,
        sync,
        synced: synced.then(|| SyncedHead {
            commit: Some("0123456789abcdef0123456789abcdef01234567".into()),
            at_ms: 1,
        }),
        telemetry: false,
        run_state: crate::api::RunState::Running,
        resolved_generation: None,
        delete_intent: false,
        created_at_ms: 0,
        updated_at_ms: 0,
    }
}

#[test]
fn only_deployed_opted_in_unpinned_running_branches_of_a_syncing_application_follow_pushes() {
    let mut connection = RepositoryManifest {
        repository: GitRepository {
            url: "https://example.com/notes.git".into(),
            branch: "main".into(),
            commit: None,
        },
        path: "app.toml".into(),
        sync: RepositorySync::Webhook,
    };
    let pinned = "0123456789abcdef0123456789abcdef01234567";
    let state = |commit, sync, synced, connection: Option<&RepositoryManifest>| {
        view(commit, sync, synced).sync_state(connection)
    };
    let syncing = Some(&connection);
    assert_eq!(state(None, true, true, syncing), SyncState::Following);
    assert_eq!(
        state(None, true, false, syncing),
        SyncState::AwaitingDeployment
    );
    assert_eq!(state(Some(pinned), true, true, syncing), SyncState::Pinned);
    assert_eq!(state(None, false, true, syncing), SyncState::NotOptedIn);
    let mut stopped = view(None, true, true);
    stopped.run_state = crate::api::RunState::Stopped;
    assert_eq!(stopped.sync_state(syncing), SyncState::Stopped);
    assert!(!SyncState::Stopped.listed(), "sync deploys nothing stopped");
    assert_eq!(state(None, true, true, None), SyncState::Off);
    connection.sync = RepositorySync::Off;
    assert_eq!(state(None, true, true, Some(&connection)), SyncState::Off);
}

#[test]
fn sync_settings_decode_with_a_default_interval_and_validate_its_range() {
    let decode = |toml: &str| {
        toml::from_str::<RepositorySync>(toml).expect("the repository sync deserializes")
    };
    assert_eq!(
        decode("mode = 'poll'"),
        RepositorySync::Poll {
            interval_seconds: RepositorySync::DEFAULT_INTERVAL
        }
    );
    assert_eq!(decode("mode = 'webhook'"), RepositorySync::Webhook);
    let mut errors = Vec::new();
    RepositorySync::Poll {
        interval_seconds: 10,
    }
    .validate("spec.manifest.sync", &mut errors);
    assert_eq!(errors[0].path, "spec.manifest.sync.interval_seconds");
    assert_eq!(
        RepositorySync::Webhook
            .validate_webhook_url("https://github.com/example/notes.git", "spec.manifest.sync",),
        Ok(())
    );
    for unsupported in [
        "git@github.com:example/notes.git",
        "https://gitea.example.com/example/notes.git",
    ] {
        let errors = RepositorySync::Webhook
            .validate_webhook_url(unsupported, "spec.manifest.sync")
            .expect_err("non-GitHub HTTPS URLs are rejected for webhook sync");
        assert_eq!(errors.0.len(), 1, "{unsupported}");
        assert_eq!(errors.0[0].code, ApiErrorCode::GitRepositoryInvalid);
        assert_eq!(errors.0[0].path, "spec.manifest.sync");
    }
}
