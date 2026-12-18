//! The ACME account piqueld orders DNS-01 certificates with,
//! `ingress.acme`: its certificate authority's directory and its contact.
use super::SettingSource;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Let's Encrypt's production ACME directory, the default certificate
/// authority.
pub const LETS_ENCRYPT_DIRECTORY: &str = "https://acme-v02.api.letsencrypt.org/directory";

/// ACME account settings, the body of `PUT /api/v1/system/acme`. An omitted
/// field takes its default, unless the configuration file sets it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AcmeSettings {
    /// The certificate authority's ACME directory URL, which must be HTTPS;
    /// omitted, Let's Encrypt's production CA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// An email address the certificate authority may send expiry and policy
    /// notices to; omitted or empty, none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

impl AcmeSettings {
    /// The directory URL, Let's Encrypt's when unset.
    #[must_use]
    pub fn directory(&self) -> &str {
        self.directory.as_deref().unwrap_or(LETS_ENCRYPT_DIRECTORY)
    }

    /// The contact email, `None` when unset or empty.
    #[must_use]
    pub fn email(&self) -> Option<&str> {
        self.email.as_deref().filter(|email| !email.is_empty())
    }

    /// The settings with each field `pinned` sets taken from it, and the
    /// others from `self`.
    #[must_use]
    pub fn under(self, pinned: &Self) -> Self {
        Self {
            directory: pinned.directory.clone().or(self.directory),
            email: pinned.email.clone().or(self.email),
        }
    }

    /// The fields set, such as `directory https://…, email admin@example.com`,
    /// for the CLI and the dashboard.
    #[must_use]
    pub fn describe(&self) -> String {
        let directory = self
            .directory
            .as_ref()
            .map(|directory| format!("directory {directory}"));
        let email = self.email.as_ref().map(|email| format!("email {email}"));
        directory
            .into_iter()
            .chain(email)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Whether both settings name the same directory and contact.
    #[must_use]
    pub fn same_account(&self, other: &Self) -> bool {
        self.directory() == other.directory() && self.email() == other.email()
    }

    /// Checks that the directory is an HTTPS URL and the email, when set, an
    /// email address without whitespace.
    ///
    /// # Errors
    /// Returns which field is invalid.
    pub fn check(&self) -> Result<(), AcmeSettingsError> {
        if !url::Url::parse(self.directory()).is_ok_and(|url| url.scheme() == "https") {
            return Err(AcmeSettingsError::Directory);
        }
        if self.email().is_some_and(|email| {
            email.contains(char::is_whitespace)
                || !email
                    .split_once('@')
                    .is_some_and(|(user, domain)| !user.is_empty() && !domain.is_empty())
        }) {
            return Err(AcmeSettingsError::Email);
        }
        Ok(())
    }
}

/// Why [`AcmeSettings::check`] refused the settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AcmeSettingsError {
    /// The directory isn't an HTTPS URL.
    #[error("the ACME directory must be an HTTPS URL")]
    Directory,
    /// The email isn't an email address.
    #[error("the ACME email must be an email address")]
    Email,
}

/// The ACME account in effect, from `GET /api/v1/system/acme`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct AcmeAccount {
    /// The certificate authority's ACME directory URL.
    pub directory: String,
    /// Where the directory comes from: `default`, saved through the API
    /// (`changed`), or the configuration file's `ingress.acme.directory`
    /// (`configured`), which the API can't change.
    pub directory_source: SettingSource,
    /// The contact email, absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Where the email comes from, as for the directory, from
    /// `ingress.acme.email`.
    pub email_source: SettingSource,
    /// Saved fields the configuration file overrides, which apply once it
    /// stops setting them; absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overridden: Option<AcmeSettings>,
    /// DNS-01 certificates piqueld holds or is ordering.
    pub certificates: u32,
    /// Those a route still needs whose latest order or renewal failed.
    pub failing: u32,
}

impl AcmeAccount {
    /// The settings in effect, to change and save again, leaving a default
    /// directory unset.
    #[must_use]
    pub fn settings(&self) -> AcmeSettings {
        AcmeSettings {
            directory: (self.directory_source != SettingSource::Default)
                .then(|| self.directory.clone()),
            email: self.email.clone(),
        }
    }

    /// Whether the configuration file sets both fields.
    #[must_use]
    pub const fn pinned(&self) -> bool {
        matches!(self.directory_source, SettingSource::Configured)
            && matches!(self.email_source, SettingSource::Configured)
    }

    /// Whether settings are saved, in effect or overridden, which resetting
    /// forgets.
    #[must_use]
    pub const fn saved(&self) -> bool {
        matches!(self.directory_source, SettingSource::Changed)
            || matches!(self.email_source, SettingSource::Changed)
            || self.overridden.is_some()
    }
}
