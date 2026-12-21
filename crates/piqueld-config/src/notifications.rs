//! Notification destinations the configuration file declares, each in a
//! `[[notifications.destinations]]` table.
use super::{ConfigError, Credential, CredentialFile, schema_from_raw};
use piqueld_core::ApplicationId;
use piqueld_core::ErrorChain as _;
use piqueld_core::observability::{
    ApplicationSelection, CategoryRule, DestinationKind, DestinationName, DestinationRequest,
    DestinationSettings, NotificationCategory, NotificationMessage,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use utoipa::ToSchema;

/// Where the daemon sends notifications, besides the destinations stored
/// through the API.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NotificationsConfig {
    /// Notification destinations, one `[[notifications.destinations]]`
    /// table each. Each pins the destination of its name: the API,
    /// `piquelctl notification` and the dashboard can't change it, and a
    /// destination of that name set through them is kept, unused, until the
    /// file no longer declares it.
    #[serde(default)]
    #[schema(default = json!([]))]
    pub destinations: Vec<DestinationConfig>,
}

impl NotificationsConfig {
    /// Refuses two destinations of the same name.
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        let mut names = BTreeSet::new();
        for destination in &self.destinations {
            ConfigError::require(
                names.insert(&destination.name),
                format!(
                    "notifications.destinations: {} is declared twice",
                    destination.name
                ),
            )?;
        }
        Ok(())
    }
}

/// A notification destination the configuration file declares. Its schema
/// is that of its TOML form, `RawDestinationConfig`.
///
/// ```toml
/// [[notifications.destinations]]
/// name = "ops"
/// kind = "slack"
/// url_file = "ops-webhook"
/// categories = ["build_failures", "deployment_failures", "recovery"]
/// ```
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawDestinationConfig")]
pub struct DestinationConfig {
    /// Its unique name.
    pub name: DestinationName,
    /// Its webhook URL, a credential.
    pub url: Credential,
    /// What it receives and how.
    pub settings: DestinationSettings,
}

/// A notification destination. Settings it omits take the defaults of a
/// destination created in the dashboard.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct RawDestinationConfig {
    /// Its unique name: 1–63 lowercase letters, digits and dashes,
    /// starting with a letter and ending with a letter or digit.
    #[schema(value_type = String)]
    name: DestinationName,
    /// Payload format: `json`, `discord` or `slack`.
    #[serde(default)]
    #[schema(value_type = String, default = "json")]
    kind: DestinationKind,
    /// File holding the webhook URL: HTTPS, or HTTP to a loopback address.
    url_file: CredentialFile,
    /// Whether it receives notifications.
    #[serde(default = "enabled")]
    #[schema(default = true)]
    enabled: bool,
    /// Categories it receives. Omitted, every category but
    /// `deployment_succeeded`; `[]` receives none.
    #[schema(value_type = Option<Vec<String>>)]
    categories: Option<BTreeSet<NotificationCategory>>,
    /// Text sent with each notification of the category `<category>`, such
    /// as a Discord role mention. The category must be one it receives.
    #[serde(default)]
    #[schema(value_type = BTreeMap<String, String>)]
    messages: BTreeMap<NotificationCategory, NotificationMessage>,
    /// Applications it receives notifications about, by ID. Omitted, every
    /// application; `[]` none, leaving daemon-wide notifications.
    #[schema(value_type = Option<Vec<String>>)]
    applications: Option<BTreeSet<ApplicationId>>,
    /// Whether it receives notifications about previews.
    #[serde(default)]
    #[schema(default = false)]
    previews: bool,
}

/// A destination is enabled unless it says otherwise.
const fn enabled() -> bool {
    true
}

impl TryFrom<RawDestinationConfig> for DestinationConfig {
    type Error = String;
    fn try_from(raw: RawDestinationConfig) -> Result<Self, Self::Error> {
        let defaults = DestinationSettings::new(raw.kind);
        let mut categories = match raw.categories {
            Some(categories) => categories
                .into_iter()
                .map(|category| (category, CategoryRule::default()))
                .collect(),
            None => defaults.categories,
        };
        for (category, message) in raw.messages {
            let rule = categories.get_mut(&category).ok_or_else(|| {
                format!(
                    "{}: messages.{category} needs {category} in categories",
                    raw.name
                )
            })?;
            rule.message = Some(message);
        }
        let url = Credential::read("url", raw.url_file).map_err(|error| error.chain())?;
        if url
            .value()
            .is_some_and(|url| !DestinationRequest::accepts_url(url))
        {
            return Err(format!(
                "{}: the URL {url} must be HTTPS, or HTTP to a loopback address, with a host and no user information or fragment",
                raw.name
            ));
        }
        Ok(Self {
            url,
            settings: DestinationSettings {
                kind: raw.kind,
                enabled: raw.enabled,
                categories,
                applications: raw
                    .applications
                    .map_or(ApplicationSelection::All, ApplicationSelection::Only),
                previews: raw.previews,
            },
            name: raw.name,
        })
    }
}

schema_from_raw!(DestinationConfig => RawDestinationConfig);
