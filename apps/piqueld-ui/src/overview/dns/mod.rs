//! DNS provider accounts: the draft the provider dialog edits, and where to
//! create its credentials.
use piqueld_client::system::{
    DnsCredentials, DnsProviderAccount, DnsProviderKind, DnsProviderName, DnsProviderNameError,
    DnsProviderRequest, OvhEndpoint,
};

/// Cloudflare's form for a new API token, filled in with the permissions
/// piqueld needs, Zone Read and DNS Edit, on every zone.
const CLOUDFLARE_TOKEN: &str = "https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=%5B%7B%22key%22%3A%22zone%22%2C%22type%22%3A%22read%22%7D%2C%7B%22key%22%3A%22dns%22%2C%22type%22%3A%22edit%22%7D%5D&accountId=%2A&zoneId=all&name=piqueld";

/// The account the dialog edits. Credentials are typed again rather than
/// shown, since the daemon never returns them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsProviderDraft {
    /// Its name.
    pub name: String,
    /// Whether it edits an existing account, whose name is fixed.
    pub existing: bool,
    /// Whether to send the credentials typed below. A new account always
    /// does; an existing one keeps its own otherwise.
    pub replace_credentials: bool,
    /// The provider whose credentials are typed.
    pub kind: DnsProviderKind,
    /// The Cloudflare API token.
    pub api_token: String,
    /// The OVH account's region.
    pub endpoint: OvhEndpoint,
    /// The OVH application key.
    pub application_key: String,
    /// The OVH application secret.
    pub application_secret: String,
    /// The OVH consumer key.
    pub consumer_key: String,
    /// Whether piqueld maintains routes' DNS records in its zones.
    pub manage_records: bool,
}

impl DnsProviderDraft {
    /// The draft of `account`, in its OVH region, or of a new Cloudflare
    /// account.
    #[must_use]
    pub fn new(account: Option<&DnsProviderAccount>) -> Self {
        Self {
            name: account.map_or_else(String::new, |account| account.name.to_string()),
            existing: account.is_some(),
            replace_credentials: account.is_none(),
            kind: account.map_or(DnsProviderKind::Cloudflare, |account| account.kind),
            api_token: String::new(),
            endpoint: (account.and_then(|account| account.endpoint)).unwrap_or(OvhEndpoint::OvhEu),
            application_key: String::new(),
            application_secret: String::new(),
            consumer_key: String::new(),
            manage_records: account.is_some_and(|account| account.manage_records),
        }
    }

    /// The account's name and the request saving it. The daemon trims and
    /// checks the credentials.
    ///
    /// # Errors
    /// Returns why the name, trimmed, isn't a valid account name.
    pub fn request(&self) -> Result<(DnsProviderName, DnsProviderRequest), DnsProviderNameError> {
        let credentials = (self.replace_credentials || !self.existing).then(|| match self.kind {
            DnsProviderKind::Cloudflare => DnsCredentials::Cloudflare {
                api_token: self.api_token.clone(),
            },
            DnsProviderKind::Ovh => DnsCredentials::Ovh {
                endpoint: self.endpoint,
                application_key: self.application_key.clone(),
                application_secret: self.application_secret.clone(),
                consumer_key: self.consumer_key.clone(),
            },
        });
        Ok((
            DnsProviderName::parse(self.name.trim())?,
            DnsProviderRequest {
                credentials,
                manage_records: Some(self.manage_records),
            },
        ))
    }

    /// The provider's page creating credentials with the rights piqueld
    /// needs: Cloudflare's token form, or OVH's key form for the region.
    #[must_use]
    pub fn credentials_link(&self) -> String {
        match self.kind {
            DnsProviderKind::Cloudflare => CLOUDFLARE_TOKEN.to_owned(),
            DnsProviderKind::Ovh => {
                let base = self.endpoint.url().trim_end_matches("/1.0");
                let records = if self.manage_records {
                    "&GET=/domain/zone/*&PUT=/domain/zone/*"
                } else {
                    ""
                };
                format!(
                    "{base}/createToken/?GET=/domain/zone&POST=/domain/zone/*&DELETE=/domain/zone/*{records}"
                )
            }
        }
    }
}

#[cfg(test)]
mod tests;
