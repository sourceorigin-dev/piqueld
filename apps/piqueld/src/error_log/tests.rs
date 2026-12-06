//! Tests of the free text an error log event records apart.
use super::FreeText;
use crate::{
    api::ApplicationError,
    application::BoundaryError,
    tailnet::{CommandError, TailnetError},
};
use piqueld_core::{ErrorChain as _, ValidationError, ValidationErrors};
use piqueld_docker::{BuildError, DockerError, command::LoggedCommand};
use piqueld_store::StoreError;
use std::{os::unix::process::ExitStatusExt as _, process::ExitStatus};

/// A failed command's stdout that prints the stderr label reads the same in
/// the chain as the label printed on stderr, and stays apart in `output`,
/// found past `BuildError`'s transparent variant.
#[tokio::test]
async fn output_keeps_each_stream_apart() {
    let failed = async |stdout: &str, stderr: &str| {
        let script = format!("printf '%s' '{stdout}'; printf '%s' '{stderr}' >&2; exit 128");
        let error = LoggedCommand::run_recorded(
            tokio::process::Command::new("sh").args(["-c", &script]),
            "list Git branches",
            None,
        )
        .await
        .expect_err("the command fails");
        DockerError::from(BuildError::Command(error))
    };
    let in_stdout = failed("notice\nstderr: hint", "fatal").await;
    let in_stderr = failed("notice", "hint\nstderr: fatal").await;
    assert_eq!(in_stdout.chain_line(), in_stderr.chain_line());
    assert_eq!(
        format!("{:?}", FreeText::of(&in_stdout).output),
        r#"Some(Streams { stdout: "notice\nstderr: hint", stderr: "fatal" })"#
    );
    assert_eq!(
        format!("{:?}", FreeText::of(&in_stderr).output),
        r#"Some(Streams { stdout: "notice", stderr: "hint\nstderr: fatal" })"#
    );
}

/// A field path that holds a message's text reads the same in the chain, and
/// stays apart in `validation_errors`, found past three transparent variants.
#[test]
fn validation_errors_keep_each_record_apart() {
    let invalid = |path: &str, message: &str| {
        ApplicationError::Runtime(BoundaryError::Store(StoreError::Validation(
            ValidationErrors(vec![ValidationError {
                code: "template_invalid".to_owned(),
                path: path.to_owned(),
                message: message.to_owned(),
            }]),
        )))
    };
    let in_path = invalid("spec.services[0].environment.A: `bad", "broken");
    let in_message = invalid("spec.services[0].environment.A", "`bad: broken");
    assert_eq!(in_path.chain_line(), in_message.chain_line());
    let records = |error: &ApplicationError| format!("{:?}", FreeText::of(error).validation_errors);
    assert_ne!(records(&in_path), records(&in_message));
    assert!(records(&in_path).contains(r#"path: "spec.services[0].environment.A: `bad""#));
}

/// A failed `tailscale` command's stderr stays apart in `stderr`, found past
/// `TailnetError`'s transparent variant.
#[test]
fn tailscale_stderr_stays_apart() {
    let error = TailnetError::Command(CommandError::Failed {
        operation: "serve".to_owned(),
        status: ExitStatus::from_raw(256),
        stderr: "denied\nerror=forged".to_owned(),
    });
    assert_eq!(FreeText::of(&error).stderr, Some("denied\nerror=forged"));
}

/// An error event logs the error's causes, on one line.
#[test]
fn an_error_is_logged_with_its_causes_on_one_line() {
    #[derive(Debug, thiserror::Error)]
    #[error("image cleanup failed")]
    struct Failed(#[source] std::io::Error);
    let logs = piqueld_core::testing::Logs::default();
    {
        let _capture = logs.capture();
        log_error!(
            WARN,
            Failed(std::io::Error::other("registry answered:\nbad gateway")),
            "image cleanup failed"
        );
    }
    assert_eq!(
        logs.text(),
        "image cleanup failed error=image cleanup failed: registry answered:\\nbad gateway\n"
    );
}
