//! An existing GitHub App the configuration file declares, in `[github.app]`.
use super::{Credential, CredentialFile, schema_from_raw};
use piqueld_core::ErrorChain as _;
use piqueld_core::github::GithubLogin;
use serde::Deserialize;
use utoipa::ToSchema;

/// The `[github]` table.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GithubConfig {
    /// The GitHub App piqueld reads private repositories and receives pushes
    /// as. Setting it pins the app: the API, `piquelctl github` and the
    /// dashboard can't connect, change or turn push delivery on or off, and
    /// an app connected through them is kept, unused, until the file no
    /// longer sets it.
    pub app: Option<GithubAppConfig>,
}

/// An existing GitHub App configured in `[github.app]`.
///
/// ```toml
/// [github.app]
/// id = 123456
/// slug = "piqueld-example"
/// owner = "example"
/// organization = true
/// private_key_file = "github-app-key"
/// webhook_secret_file = "github-webhook-secret"
/// ```
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawGithubAppConfig")]
pub struct GithubAppConfig {
    /// GitHub's ID of the app.
    pub id: i64,
    /// The app's name in its URLs.
    pub slug: String,
    /// The account or organization owning it.
    pub owner: GithubLogin,
    /// Whether `owner` is an organization.
    pub organization: bool,
    /// The PEM private key piqueld uses to sign GitHub App authentication tokens.
    pub private_key: Credential,
    /// The secret GitHub signs the app's webhook deliveries with; absent,
    /// piqueld refuses them.
    pub webhook_secret: Option<Credential>,
}

/// An existing GitHub App, from its settings page on GitHub.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct RawGithubAppConfig {
    /// The app's ID, under About on its settings page.
    id: i64,
    /// The app's name in its URLs, as in `https://github.com/apps/<slug>`.
    slug: String,
    /// The account or organization owning it.
    #[schema(value_type = String)]
    owner: GithubLogin,
    /// Whether `owner` is an organization.
    #[serde(default)]
    #[schema(default = false)]
    organization: bool,
    /// File holding one of the app's unencrypted RSA private keys, in PEM.
    private_key_file: CredentialFile,
    /// File holding the app's webhook secret. Set it to receive the pushes
    /// the app reports to piqueld's webhook URL; without it, piqueld refuses
    /// them and only reads repositories.
    webhook_secret_file: Option<CredentialFile>,
}

impl TryFrom<RawGithubAppConfig> for GithubAppConfig {
    type Error = String;
    fn try_from(raw: RawGithubAppConfig) -> Result<Self, Self::Error> {
        if raw.id <= 0 {
            return Err("github.app.id must be the app's positive ID".into());
        }
        let slug_valid = !raw.slug.is_empty()
            && (raw.slug.bytes())
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !slug_valid {
            return Err(format!(
                "github.app.slug {:?} must be lowercase letters, digits and dashes",
                raw.slug
            ));
        }
        let private_key =
            Credential::read("private_key", raw.private_key_file).map_err(|error| error.chain())?;
        if private_key.value().is_some_and(|pem| {
            openssl::pkey::PKey::private_key_from_pem_passphrase(pem.as_bytes(), b"")
                .and_then(|key| key.rsa())
                .is_err()
        }) {
            return Err(format!(
                "github.app.private_key_file: expected an unencrypted RSA private key in PEM format in {private_key}"
            ));
        }
        Ok(Self {
            id: raw.id,
            slug: raw.slug,
            owner: raw.owner,
            organization: raw.organization,
            private_key,
            webhook_secret: raw
                .webhook_secret_file
                .map(|file| Credential::read("webhook_secret", file))
                .transpose()
                .map_err(|error| error.chain())?,
        })
    }
}

schema_from_raw!(GithubAppConfig => RawGithubAppConfig);
