//! Reports about stored secrets and the secret key.

use piqueld_client::{EnvironmentView, SecretMetadata, StoredSecret};

report!(Vec<SecretMetadata> as [SecretMetadata], self, out, {
    for secret in self {
        out.line(format_args!(
            "{}  generation {}{}{}",
            secret.name,
            secret.generation,
            if secret.unavailable {
                "  value unavailable; the next deploy generates a new one"
            } else {
                ""
            },
            if secret.deleting {
                "  deletion pending; retry delete"
            } else {
                ""
            }
        ))?;
    }
    Ok(())
});

/// Stored secrets with their access, naming environments.
pub(crate) struct StoredSecretsReport<'a> {
    /// The stored secrets to print.
    pub(crate) secrets: &'a [StoredSecret],
    /// The environments, to name those that may mount each secret.
    pub(crate) environments: &'a [EnvironmentView],
}
report!(StoredSecretsReport<'_> as [StoredSecret] = secrets, self, out, {
    for secret in self.secrets {
        let metadata = &secret.metadata;
        out.line(format_args!(
            "{}  generation {}  {}{}{}",
            metadata.name,
            metadata.generation,
            secret.access.describe(self.environments),
            if metadata.unavailable {
                "  value unavailable; replace value and deploy"
            } else {
                ""
            },
            if metadata.deleting {
                "  deletion pending; retry delete"
            } else {
                ""
            }
        ))?;
    }
    Ok(())
});

/// One stored secret after a change, naming the environments that may mount it.
pub(crate) struct StoredSecretReport<'a> {
    /// The secret that changed.
    pub(crate) secret: &'a StoredSecret,
    /// The environments, to name those that may mount the secret.
    pub(crate) environments: &'a [EnvironmentView],
}
report!(StoredSecretReport<'_> as StoredSecret = secret, self, out, {
    out.line(format_args!(
        "Saved {} generation {}, mountable by {}. Deploy to use it.",
        self.secret.metadata.name,
        self.secret.metadata.generation,
        self.secret.access.describe(self.environments)
    ))
});

report!(SecretMetadata, self, out, {
    out.line(format_args!(
        "Generated {} generation {}. Deploy the environment to use it.",
        self.name, self.generation
    ))
});

report!(piqueld_client::SecretKeyRecovery, self, out, {
    out.line(format_args!(
        "Secret key recovered: {} values discarded across {} secrets in {} environments and {} applications.",
        self.discarded_versions,
        self.affected_secrets,
        self.affected_environments,
        self.affected_applications,
    ))?;
    out.line(
        "Running services keep their Docker secrets. Supply replacement values, then deploy.",
    )?;
    if self.deleted_destinations > 0 {
        out.line(format_args!(
            "{} notification destinations were deleted with their URLs; create them again.",
            self.deleted_destinations
        ))?;
    }
    if self.deleted_dns_providers > 0 {
        out.line(format_args!(
            "{} DNS provider accounts were deleted with their credentials; add them again.",
            self.deleted_dns_providers
        ))?;
    }
    if self.deleted_ssh_repositories > 0 {
        out.line(format_args!(
            "Deleted {} saved SSH repositories with their private keys. Add those repositories again.",
            self.deleted_ssh_repositories
        ))?;
    }
    if self.deleted_push_registrations > 0 {
        out.line(format_args!(
            "{} push relay registrations were deleted with their secrets. Their phone subscriptions stop working, and expire at the relay after 30 days. piqueld registers again while `push.enabled` is on.",
            self.deleted_push_registrations
        ))?;
    }
    if self.deleted_telemetry_collectors > 0 {
        out.line("Recovery deleted the saved telemetry collector and its headers. A configured collector stays active.")?;
    }
    if self.disconnected_github_app {
        out.line(
            "Recovery deleted the saved GitHub App credentials. An app set in the configuration file stays active. Otherwise reconnect before deploying from private repositories.",
        )?;
    }
    if self.disconnected_tunnel {
        out.line("Cloudflare Tunnel credentials were removed. The public route mode is unchanged. Reconnect the tunnel before serving traffic through it.")?;
    }
    if self.disconnected_tailnet_services {
        out.line(
            "Tailscale Services OAuth credentials were removed; connect them again from Settings or `piquelctl tailnet services set`.",
        )?;
    }
    out.line("The next stored value generates a new key; back it up with the database.")
});
