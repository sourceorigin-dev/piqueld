//! Renders a notification for Discord, Slack or a versioned JSON webhook.
use piqueld_core::{
    Event,
    observability::{NotificationCategory, NotificationSubject},
};
use serde_json::{Value, json};

/// One notification, ready to render for a destination.
pub(super) struct Notification<'a> {
    /// What it reports; `None` for a test notification.
    pub(super) category: Option<NotificationCategory>,
    /// The event the notification reports.
    pub(super) event: &'a Event,
    /// Names of the application and environment it is about.
    pub(super) subject: &'a NotificationSubject,
    /// The destination's text for the category.
    pub(super) message: Option<&'a str>,
}

/// How a notification looks: an emoji, a title and a Discord embed colour.
struct Heading {
    /// Emoji that opens the message.
    emoji: &'static str,
    /// Title of the message.
    title: &'static str,
    /// Discord embed colour, as `0xRRGGBB`.
    color: u32,
}

/// Embed colour for failures.
const RED: u32 = 0x00ED_4245;
/// Embed colour for degraded services.
const AMBER: u32 = 0x00F0_B232;
/// Embed colour for recoveries and successful deployments.
const GREEN: u32 = 0x0057_F287;
/// Embed colour for security events and test notifications.
const BLURPLE: u32 = 0x0058_65F2;
/// Embed colour for the daemon starting.
const BLUE: u32 = 0x0034_98DB;

impl Notification<'_> {
    /// The emoji, title and colour of its category, so what went wrong shows
    /// at a glance.
    const fn heading(&self) -> Heading {
        let (emoji, title, color) = match self.category {
            Some(NotificationCategory::BuildFailures) => ("❌", "Build failed", RED),
            Some(NotificationCategory::DeploymentFailures) => ("❌", "Deployment failed", RED),
            Some(NotificationCategory::ServiceDegradation) => ("⚠️", "Service degraded", AMBER),
            Some(NotificationCategory::DaemonFailures) => ("🛑", "Daemon failure", RED),
            Some(NotificationCategory::Recovery) => ("✅", "Recovered", GREEN),
            Some(NotificationCategory::DeploymentSucceeded) => ("🚀", "Deployed", GREEN),
            Some(NotificationCategory::Security) => ("🔐", "Security event", BLURPLE),
            Some(NotificationCategory::DaemonStarted) => ("🔄", "Daemon started", BLUE),
            Some(NotificationCategory::DaemonRolledBack) => ("⏪", "Daemon rolled back", AMBER),
            Some(NotificationCategory::UpdateAvailable) => ("⬆️", "Update available", BLUE),
            Some(NotificationCategory::UpdateSucceeded) => ("✅", "Update succeeded", GREEN),
            Some(NotificationCategory::UpdateFailed) => ("❌", "Update failed", RED),
            None => ("🔔", "Test notification", BLURPLE),
        };
        Heading {
            emoji,
            title,
            color,
        }
    }

    /// The category title with the application and environment names, when known.
    fn title(&self) -> String {
        let heading = self.heading();
        let title = format!("{} {}", heading.emoji, heading.title);
        match self.subject.describe() {
            Some(subject) => format!("{title} · {subject}"),
            None => title,
        }
    }

    /// The Slack alert, linking to the dashboard when it has a public URL.
    pub(super) fn slack(&self, dashboard: &str) -> Value {
        let mut text = self.title();
        if !dashboard.is_empty()
            && let Some(path) = self.link()
            && path
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"/-#".contains(&byte))
        {
            text = format!("{text}\n<{dashboard}{path}|Open dashboard>");
        }
        json!({"text": text, "unfurl_links": false, "unfurl_media": false})
    }

    /// What happened, in a sentence.
    fn summary(&self) -> &str {
        self.event
            .message
            .as_deref()
            .or_else(|| self.event.diagnostic.as_ref().map(|d| d.summary.as_str()))
            .unwrap_or(match self.category {
                Some(NotificationCategory::DeploymentSucceeded) => "The deployment succeeded.",
                Some(NotificationCategory::Recovery) => "Deployments succeed again.",
                _ => &self.event.kind,
            })
    }

    /// The versioned JSON envelope a `json` destination receives.
    pub(super) fn json(&self, delivery: &str, instance: &str) -> Value {
        json!({
            "version": 2,
            "instance_id": instance,
            "delivery_id": delivery,
            "category": self.category,
            "title": self.heading().title,
            "subject": self.subject,
            "message": self.message,
            "event": self.event,
        })
    }

    /// The Discord message a `discord` destination receives: the category's
    /// message as its text, and an embed with the coloured title, what it is
    /// about, the next step and the event's time, linking to the dashboard
    /// at `dashboard` (the daemon's public URL).
    pub(super) fn discord(&self, dashboard: &str) -> Value {
        let heading = self.heading();
        let mut fields = Vec::new();
        let mut field = |name: &str, value: String, inline: bool| {
            fields.push(json!({"name": name, "value": truncate(&value, 1024), "inline": inline}));
        };
        if let Some(application) = &self.subject.application {
            field("Application", application.to_string(), true);
        }
        if let Some(environment) = &self.subject.environment {
            let name = if self.subject.preview {
                "Preview"
            } else {
                "Environment"
            };
            field(name, environment.to_string(), true);
        }
        if let Some(branch) = &self.subject.branch {
            field("Branch", format!("`{branch}`"), true);
        }
        if let Some(diagnostic) = &self.event.diagnostic {
            if !diagnostic.causes.is_empty() {
                field("Cause", diagnostic.causes.join("\n"), false);
            }
            field("Next step", diagnostic.next_action.clone(), false);
        }
        let host = dashboard
            .split_once("://")
            .map_or(dashboard, |(_, host)| host);
        let mut embed = json!({
            "title": truncate(&self.title(), 256),
            "description": truncate(self.summary(), 2000),
            "color": heading.color,
            "fields": fields,
            "footer": {"text": format!("piqueld · {host}")},
            "timestamp": piqueld_core::observability::UtcTime(self.event.created_at_ms).rfc3339(),
        });
        if let Some(path) = self.link() {
            embed["url"] = json!(format!("{dashboard}{path}"));
        }
        json!({
            "content": self.message.unwrap_or_default(),
            "embeds": [embed],
            "allowed_mentions": {"parse": ["users", "roles", "everyone"]},
        })
    }

    /// The dashboard page showing more: the updates panel for an update or
    /// its run, the diagnostic, else the environment or preview, else the
    /// application.
    fn link(&self) -> Option<String> {
        let event = self.event;
        if matches!(
            self.category,
            Some(
                NotificationCategory::UpdateAvailable
                    | NotificationCategory::UpdateSucceeded
                    | NotificationCategory::UpdateFailed
            )
        ) {
            return Some("/dashboard/system#updates".to_owned());
        }
        if let Some(diagnostic) = &event.diagnostic {
            return Some(format!("/dashboard/errors/{}", diagnostic.id));
        }
        let application = event.application_id.as_ref()?;
        Some(match &event.environment_id {
            Some(environment) if self.subject.preview => {
                format!("/dashboard/applications/{application}/previews/{environment}")
            }
            Some(environment) => {
                format!("/dashboard/applications/{application}/environments/{environment}")
            }
            None => format!("/dashboard/applications/{application}"),
        })
    }
}

/// `value` cut to at most `max` characters, ending with `…` when cut, as
/// Discord rejects longer embed texts.
fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_owned();
    }
    let mut cut: String = value.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::{ApplicationId, EnvironmentId, observability::Diagnostic};

    #[test]
    fn chat_alerts_name_the_failure_but_only_discord_includes_details() {
        let diagnostic = Diagnostic::new(
            "diagnostic-1".into(),
            piqueld_core::observability::DiagnosticCode::ServiceUpdateFailed,
            "Service web did not become healthy".into(),
        );
        let event = Event {
            id: 48_213,
            application_id: Some(
                ApplicationId::parse("app-00000001").expect("the application id parses"),
            ),
            environment_id: Some(
                EnvironmentId::parse("env-00000001").expect("the environment id parses"),
            ),
            kind: "operation_failed".into(),
            diagnostic: Some(diagnostic),
            created_at_ms: 1_792_672_425_063,
            ..Event::default()
        };
        let subject = NotificationSubject {
            application: Some("shop".parse().expect("the value parses")),
            environment: Some("feat-checkout".parse().expect("the value parses")),
            preview: true,
            branch: Some("feat/checkout".parse().expect("the value parses")),
        };
        let notification = Notification {
            category: Some(NotificationCategory::DeploymentFailures),
            event: &event,
            subject: &subject,
            message: Some("<@&1234>"),
        };
        assert_eq!(
            notification.slack("https://piqueld.example"),
            json!({
                "text": "❌ Deployment failed · shop / feat-checkout\n<https://piqueld.example/dashboard/errors/diagnostic-1|Open dashboard>",
                "unfurl_links": false,
                "unfurl_media": false,
            })
        );
        assert_eq!(
            notification.slack("")["text"],
            "❌ Deployment failed · shop / feat-checkout"
        );

        let message = notification.discord("https://piqueld.example");
        let embed = &message["embeds"][0];
        assert_eq!(message["content"], "<@&1234>");
        assert_eq!(
            embed["title"],
            "❌ Deployment failed · shop / feat-checkout"
        );
        assert_eq!(embed["description"], "Service web did not become healthy");
        assert_eq!(
            embed["url"],
            "https://piqueld.example/dashboard/errors/diagnostic-1"
        );
        assert_eq!(embed["timestamp"], "2026-10-22T12:33:45.063Z");
        assert_eq!(embed["footer"]["text"], "piqueld · piqueld.example");
        let fields: Vec<_> = embed["fields"]
            .as_array()
            .expect("the value is an array")
            .iter()
            .map(|field| field["name"].as_str().expect("the value is a string"))
            .collect();
        assert_eq!(fields, ["Application", "Preview", "Branch", "Next step"]);
        let rendered = message.to_string();
        assert!(!rendered.contains("48213") && !rendered.contains("env-00000001"));
    }
}
