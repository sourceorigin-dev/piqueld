use super::*;
use piqueld_core::names::TailnetHostname;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

/// A node that crashes after running publishes `Failed` even though its own
/// run token was cancelled by the monitor, and a superseded node's late
/// status update cannot overwrite a newer connection. Peers are identified
/// only while a node serves.
#[tokio::test]
async fn crashes_publish_failed_and_stale_updates_are_dropped() {
    let (control, supervisor) = TailnetControl::connectable(ProgramPath::default());
    let cancellation = CancellationToken::new();
    let crash = Arc::new(Notify::new());
    let release_stale = Arc::new(Notify::new());
    let attempts = Arc::new(AtomicUsize::new(0));
    let task = {
        let cancellation = cancellation.clone();
        let crash = Arc::clone(&crash);
        let release_stale = Arc::clone(&release_stale);
        let attempts = Arc::clone(&attempts);
        tokio::spawn(async move {
            supervisor
                .run_with(cancellation, move |hostname, status, run| {
                    let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                    let crash = Arc::clone(&crash);
                    let release_stale = Arc::clone(&release_stale);
                    async move {
                        status.send_replace(TailnetStatus {
                            enabled: true,
                            healthy: true,
                            state: BackendState::Running,
                            dns_name: Some(format!("{hostname}.tail.ts.net")),
                            url: Some(format!("https://{hostname}.tail.ts.net")),
                            ..TailnetStatus::default()
                        });
                        if attempt == 0 {
                            crash.notified().await;
                            run.cancel();
                            return Err(TailnetError::NoDnsName);
                        }
                        run.cancelled().await;
                        release_stale.notified().await;
                        status.send_replace(TailnetStatus {
                            enabled: true,
                            healthy: true,
                            state: BackendState::Running,
                            dns_name: Some("stale.tail.ts.net".into()),
                            ..TailnetStatus::default()
                        });
                        Ok(())
                    }
                })
                .await;
        })
    };

    assert!(!control.identifies_peers());
    let mut status_rx = control.status.clone();
    let first = TailnetNodeRequest {
        hostname: TailnetHostname::parse("first").expect("the name parses"),
    };
    control.connect(Some(StoredTailnetNode::Dedicated(first)));
    status_rx
        .wait_for(|status| status.state == BackendState::Running)
        .await
        .expect("the first node runs");
    assert!(control.identifies_peers());

    crash.notify_one();
    let failed = status_rx
        .wait_for(|status| status.state == BackendState::Failed)
        .await
        .expect("the crash publishes Failed")
        .clone();
    assert!(!failed.healthy);
    assert!(failed.message.contains("The tailnet node failed:"));
    assert!(!control.identifies_peers());

    let second = TailnetNodeRequest {
        hostname: TailnetHostname::parse("second").expect("the name parses"),
    };
    control.connect(Some(StoredTailnetNode::Dedicated(second.clone())));
    status_rx
        .wait_for(|status| status.dns_name.as_deref() == Some("second.tail.ts.net"))
        .await
        .expect("the second node runs");

    control.connect(Some(StoredTailnetNode::Dedicated(second)));
    tokio::task::yield_now().await;
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(
        control.status().dns_name.as_deref(),
        Some("second.tail.ts.net")
    );

    control.connect(None);
    release_stale.notify_one();
    tokio::task::yield_now().await;
    let stopped = control.status();
    assert!(!stopped.enabled);
    assert_eq!(stopped.state, BackendState::Stopped);
    assert_eq!(stopped.dns_name, None);
    assert!(!control.identifies_peers());

    cancellation.cancel();
    task.await.expect("the supervisor stops cleanly");
}
