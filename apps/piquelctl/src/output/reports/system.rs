//! Reports about the daemon and its host: status, DNS, statistics, doctor checks and profiles.

use super::health;
use crate::{profiles::ProfileSummary, support::join_or};
use piqueld_client::{
    DnsStatus, ImageStatus, Overview, PreviewUsage, RegistryImageStatus, SystemStatus,
    TelemetryStatus,
    observability::{Bytes, DaemonStats, Elapsed, Timestamp, Uptime},
    system::{
        AcmeAccount, Addresses, AddressesChange, BackendState, BuildMachine, BuilderCheck,
        BuilderStatus, DashboardMovePlan, DashboardMoveStarted, DashboardRollback,
        DnsProviderAccount, DnsProviders, HostConfiguration, HostKey, IngressStatus, OvhEndpoint,
        PublicDns, PublicDnsPreview, PublicIngressStatus, PublicTraffic, RecordChange,
        RegistryLoginView, SettingSource, SshRepositoryView, SystemCheck,
        TailnetServicesIntegration, TailnetStatus, TailscaleOverview, TailscaleProgram,
        TelemetryExport, TunnelAccounts, TunnelSource, TunnelState, UpdateStatus,
    },
};
use serde::Serialize;
use std::time::Duration;

/// Daemon status; JSON is the daemon's status, human output adds the transport
/// used and, when readiness answered, each ingress listener.
pub(crate) struct StatusReport<'a> {
    /// The daemon's status.
    pub(crate) status: &'a SystemStatus,
    /// The endpoint the CLI connected through, such as `Unix socket
    /// /run/piqueld/piqueld.sock`.
    pub(crate) transport: &'a str,
    /// The ingress listeners, when readiness answered.
    pub(crate) ingress: Option<&'a IngressStatus>,
}
report!(StatusReport<'_> as SystemStatus = status, self, out, {
    let s = self.status;
    out.line(format_args!(
        "daemon {} (version {}, API {}, instance {})",
        s.status, s.daemon_version, s.api_version, s.instance_id
    ))?;
    if let Some(version) = &s.version
        && let Some(commit) = version.short_commit()
    {
        let committed = version
            .committed_at_ms
            .map_or_default(|at| format!(" of {}", Timestamp(at)));
        let channel = version
            .channel
            .as_ref()
            .map_or_default(|channel| format!(", {channel} channel"));
        out.label("Built from", format_args!("commit {commit}{committed}{channel}"))?;
    }
    out.label("Transport", self.transport)?;
    if let Some(builder) = &s.builder {
        builder.render_human(out)?;
    }
    s.images.render_human(out)?;
    if s.tailscale.enabled || s.tailscale.turned_off() {
        s.tailscale.render_human(out)?;
    }
    if let Some(ingress) = self.ingress.filter(|ingress| ingress.enabled) {
        out.label(
            "Ingress",
            format_args!("{}: {}", health(ingress.healthy), ingress.message),
        )?;
        match &ingress.public {
            PublicIngressStatus::Off if ingress.gateway => out.label("Public traffic", "off")?,
            PublicIngressStatus::Off => out.label("Public traffic", "off (not confirmed)")?,
            PublicIngressStatus::Direct => out.label("Public traffic", "ports 80/443")?,
            PublicIngressStatus::Tunnel {
                id,
                connected,
                message,
            } => {
                out.label(
                    "Public traffic",
                    format_args!(
                        "Cloudflare Tunnel {id} ({})",
                        if *connected {
                            "connected"
                        } else {
                            "not connected"
                        }
                    ),
                )?;
                if !connected {
                    out.label("Tunnel problem", message)?;
                }
            }
        }
        ingress.private.render_human(out)?;
    }
    match &s.previews {
        Some(previews) => previews.render_human(out)?,
        None => out.label("Previews", "unavailable: the daemon could not count them")?,
    }
    s.telemetry.render_human(out)?;
    s.dns.render_human(out)
});

report!(piqueld_client::system::PrivateIngressStatus, self, out, {
    if !self.enabled {
        return Ok(());
    }
    out.label(
        "Private traffic",
        format_args!(
            "apps node {} ({}, {})",
            self.dns_name.as_deref().unwrap_or("not joined"),
            if self.state.is_empty() {
                "unknown"
            } else {
                &self.state
            },
            join_or(&self.addresses, "no tailnet addresses"),
        ),
    )?;
    if !self.healthy {
        out.label("Private traffic problem", &self.message)?;
    }
    if let Some(services_api) = &self.services_api {
        let state = if services_api.healthy {
            "healthy"
        } else {
            "failing"
        };
        out.label(
            "Tailscale Services API",
            format_args!("{state} ({})", services_api.message),
        )?;
    }
    Ok(())
});

report!(Vec<SshRepositoryView> as [SshRepositoryView], self, out, {
    if self.is_empty() {
        return out.line(
            "No SSH repositories: Git uses the daemon user's ~/.ssh (add one with `piquelctl ssh-repositories set`)",
        );
    }
    for (index, host) in self.iter().enumerate() {
        if index > 0 {
            out.blank()?;
        }
        host.render_human(out)?;
    }
    Ok(())
});

report!(Vec<RegistryLoginView> as [RegistryLoginView], self, out, {
    if self.is_empty() {
        return out.line(
            "No registry logins: images pull without one (add one with `piquelctl registry set`)",
        );
    }
    for login in self {
        login.render_human(out)?;
    }
    Ok(())
});

report!(RegistryLoginView, self, out, {
    let source = if self.pinned {
        "configuration file"
    } else {
        "stored"
    };
    out.label(
        self.host.as_str(),
        format_args!("{} ({source})", self.username),
    )?;
    if self.overrides_stored {
        out.label(
            "Stored login",
            "unused while the configuration file sets this host",
        )?;
    }
    Ok(())
});

report!(SshRepositoryView, self, out, {
    out.heading(self.repository.as_str())?;
    out.label("Source", self.source.label())?;
    out.label("Public key", &self.public_key)?;
    if self.host_keys.is_empty() {
        out.label(
            "Host keys",
            "missing, verify the server keys before checking access",
        )?;
    } else if self.trust_configured {
        out.label("Host keys", "set in the configuration file")?;
    }
    for key in &self.host_keys {
        out.label(
            "Trusts",
            format_args!("{} {}", key.key.kind(), key.fingerprint),
        )?;
    }
    if self.overrides_stored {
        out.label(
            "Saved repository",
            "unused while the configuration file sets this repository",
        )?;
    }
    Ok(())
});

report!(Vec<HostKey> as [HostKey], self, out, {
    for key in self {
        out.line(format_args!("{}  {}", key.fingerprint, key.key))?;
    }
    Ok(())
});

report!(TailnetServicesIntegration, self, out, {
    if let Some(url) = &self.login_url {
        out.label("Apps node login URL", url)?;
    }
    if !self.configured {
        return out.line(
            "Tailscale Services API: not configured (set with `piquelctl tailnet services set`)",
        );
    }
    let state = match &self.status {
        Some(status) if status.healthy => "healthy",
        Some(_) => "failing",
        None => "configured",
    };
    out.line(format_args!("Tailscale Services API ({state})"))?;
    out.label("Source", self.source.label())?;
    if let Some(id) = &self.oauth_client_id {
        out.label("OAuth client ID", id)?;
    }
    if let Some(tag) = &self.tag {
        out.label("Tag", tag)?;
    }
    if let Some(status) = &self.status {
        out.label("Status", &status.message)?;
    }
    if self.source == SettingSource::Configured && self.stored {
        out.label(
            "Stored credentials",
            "unused while `[ingress.private.services]` is set in the configuration file",
        )?;
    }
    Ok(())
});

report!(TelemetryExport, self, out, {
    let Some(endpoint) = &self.endpoint else {
        return out.line("Telemetry collector: not set (set with `piquelctl telemetry set`)");
    };
    out.label("Telemetry collector", endpoint)?;
    out.label("Source", self.source.label())?;
    if self.unavailable {
        out.label(
            "Export",
            "unavailable, check the secret key and daemon logs",
        )?;
    }
    out.label("Headers", if self.headers { "set" } else { "none" })?;
    if self.source == SettingSource::Configured && self.stored {
        out.label(
            "Saved collector",
            "unused while `[telemetry] endpoint` is set in the configuration file",
        )?;
    }
    Ok(())
});

report!(TelemetryStatus, self, out, {
    if self.destinations.is_empty() {
        return out.label(
            "Telemetry",
            "not exported (no active collector or environment receiver)",
        );
    }
    for destination in &self.destinations {
        let state = destination.state();
        let receiver = destination.receiver.as_ref().map_or_default(|receiver| {
            match (&receiver.application, &receiver.environment) {
                (Some(application), Some(environment)) => {
                    format!("{application} {environment} at ")
                }
                _ => format!("{} at ", receiver.environment_id),
            }
        });
        let last = destination
            .last_success_ms
            .map_or_default(|at| format!(", last export at {}", Timestamp(at)));
        let headers = destination
            .headers
            .as_ref()
            .map_or_default(|headers| format!(", headers {headers}"));
        out.label(
            "Telemetry",
            format_args!(
                "{receiver}{} ({state}{last}, {} records dropped{headers})",
                destination.endpoint, destination.dropped
            ),
        )?;
    }
    out.label("Telemetry exports", self.exported())
});

report!(BuilderStatus, self, out, {
    out.label(
        "Build machine",
        format_args!(
            "{} pushing to {} ({})",
            self.endpoint,
            self.repository,
            checked(self.last_check.as_ref())
        ),
    )
});

report!(UpdateStatus, self, out, {
    out.line(format_args!(
        "piqueld {} follows the {} channel",
        self.current.number, self.channel
    ))?;
    match &self.latest {
        Some(latest) if self.available => {
            out.label("Update available", &latest.version.number)?;
            out.label("Release notes", &latest.notes_url)?;
            for notes in &self.release_notes {
                out.heading(&notes.version.number)?;
                if notes.sections.is_empty() && notes.changelog.is_empty() {
                    out.line("  No changes listed.")?;
                }
                let changelog = (!notes.changelog.is_empty())
                    .then_some((Some("Full changelog"), &notes.changelog));
                let groups = notes
                    .sections
                    .iter()
                    .map(|section| (section.heading.as_deref(), &section.changes))
                    .chain(changelog);
                for (heading, changes) in groups {
                    if let Some(heading) = heading {
                        out.line(format_args!("  {heading}"))?;
                    }
                    for change in changes {
                        let mut lines = change.lines();
                        out.line(format_args!("  - {}", lines.next().unwrap_or_default()))?;
                        for line in lines {
                            out.line(format_args!("    {line}"))?;
                        }
                    }
                }
            }
            if let Some(how) = self.how_to_update() {
                out.label("To update", how)?;
            }
        }
        Some(latest) => out.label(
            "Up to date",
            format_args!(
                "the newest {} build is {}",
                self.channel, latest.version.number
            ),
        )?,
        None => {}
    }
    match self.checked_at_ms {
        Some(at) => out.label("Last checked", Timestamp(at))?,
        None => out.label("Last checked", "never")?,
    }
    if let Some(error) = &self.error {
        out.label("Last check failed", error)?;
    }
    match self.check_schedule() {
        Some(every) => out.label("Checks", every)?,
        None => out.label("Checks", "off: the daemon setting updates.check")?,
    }
    if let Some(previous) = &self.previous {
        out.label("Previous build", previous)?;
    }
    for backup in &self.backups {
        out.label(
            "Backup",
            format_args!(
                "{}, taken at {} by piqueld {}",
                backup.name,
                Timestamp(backup.created_at_ms),
                backup.taken_by
            ),
        )?;
    }
    if let Some(run) = &self.run {
        let when = run.finished_at_ms.unwrap_or(run.started_at_ms);
        out.label(
            "Last update",
            format_args!("{}: {} at {}", run.subject(), run.state, Timestamp(when)),
        )?;
        if let Some(message) = &run.message {
            out.label("Update message", message)?;
        }
    }
    Ok(())
});

report!(BuildMachine, self, out, {
    match &self.status {
        Some(status) => status.render_human(out)?,
        None if self.source == SettingSource::Default => out.label(
            "Build machine",
            "none, images build on this host's Docker Engine (connect one with `piquelctl builder connect`)",
        )?,
        None => out.label(
            "Build machine",
            "Buildx registration failed. Check the daemon log and reconnect. Only build.unavailable=local allows local builds.",
        )?,
    }
    out.label("Source", self.source.label())?;
    if self.source == SettingSource::Configured && self.stored {
        out.label(
            "Stored build machine",
            "unused while `[build]` sets builder and repository in the configuration file",
        )?;
    }
    Ok(())
});

report!(BuilderCheck, self, out, {
    out.label("Build machine", checked(Some(self)))
});

/// How a check of the build machine went, or that none was made yet.
fn checked(check: Option<&BuilderCheck>) -> String {
    match check {
        None => "not checked yet".to_owned(),
        Some(check) if check.reachable => {
            format!("reachable at {}", Timestamp(check.checked_at_ms))
        }
        Some(check) => format!(
            "check failed at {}: {}",
            Timestamp(check.checked_at_ms),
            check.message.as_deref().unwrap_or("no reason given")
        ),
    }
}

report!(ImageStatus, self, out, {
    match self.cleaned_at_ms {
        Some(at) => out.label(
            "Built images",
            format_args!(
                "{} kept; cleanup removed {} bytes of images since the daemon started (last run at {})",
                self.images,
                self.reclaimed_bytes,
                Timestamp(at)
            ),
        ),
        None => out.label("Built images", "not cleaned up yet"),
    }?;
    if let Some(registry) = &self.registry {
        registry.render_human(out)?;
    }
    Ok(())
});

report!(RegistryImageStatus, self, out, {
    let held = self.images.map_or_else(
        || format!("{} not listed yet", self.repository),
        |images| format!("{images} in {}", self.repository),
    );
    let deleted = format!(
        "{held}; cleanup deleted {} since the daemon started",
        self.deleted_images
    );
    match &self.failure {
        None => out.label("Registry images", deleted),
        Some(reason) => out.label(
            "Registry images",
            format_args!("{deleted}; the last cleanup couldn't delete them all: {reason}"),
        ),
    }
});

report!(PreviewUsage, self, out, {
    let limits = &self.limits;
    let count = |count: u32, max: u32| {
        let over = if count > max {
            " (over the limit: existing previews keep running, new ones are refused)"
        } else {
            ""
        };
        format!("{count} of {max}{over}")
    };
    out.label("Previews", count(self.total, limits.max_total))?;
    out.label(
        "Preview usage",
        format_args!(
            "{} millicores and {} bytes of limits across preview replicas",
            self.cpu_millis, self.memory_bytes
        ),
    )?;
    if self.unlimited_replicas > 0 {
        out.label(
            "Unlimited replicas",
            format_args!(
                "{} preview replicas deployed before the limits applied run without them until redeployed",
                self.unlimited_replicas
            ),
        )?;
    }
    out.label(
        "Preview services",
        format_args!(
            "{} millicores and {} bytes unless they set limits; replicas capped at {}",
            limits.default_cpu_millis, limits.default_memory_bytes, limits.max_replicas
        ),
    )?;
    for application in &self.applications {
        out.label(
            &format!("Previews of {}", application.name),
            count(application.previews, limits.max_per_application),
        )?;
    }
    Ok(())
});

/// ` (ovh-ca)` for an OVH account in that region, or nothing.
fn region(endpoint: Option<OvhEndpoint>) -> String {
    endpoint.map_or_else(String::new, |endpoint| format!(" ({endpoint})"))
}

/// `, manages route records` for a provider that manages them, or nothing.
const fn manages_records(manage_records: bool) -> &'static str {
    if manage_records {
        ", manages route records"
    } else {
        ""
    }
}

report!(DnsStatus, self, out, {
    for provider in &self.providers {
        out.label(
            "DNS provider",
            format_args!(
                "{}{} ({}{}): {}",
                provider
                    .name
                    .as_ref()
                    .map_or_else(String::new, |name| format!("{name}: ")),
                provider.kind,
                health(provider.healthy),
                manages_records(provider.manage_records),
                join_or(&provider.zones, "no zones"),
            ),
        )?;
        if !provider.healthy {
            out.label("DNS problem", &provider.message)?;
        }
    }
    for certificate in &self.certificates {
        out.label(
            "Certificate",
            format_args!(
                "{} for {} (expires at {})",
                certificate.name,
                join_or(&certificate.hostnames, "no routes"),
                certificate
                    .expires_at_ms
                    .map_or_else(|| "never issued".into(), |at| Timestamp(at).to_string()),
            ),
        )?;
        if let Some(error) = &certificate.error {
            out.label("Certificate problem", error)?;
        }
    }
    Ok(())
});

report!(TunnelAccounts, self, out, {
    if self.accounts.is_empty() {
        return out.line("No Cloudflare accounts visible to this provider.");
    }
    for account in &self.accounts {
        out.label(&account.name, &account.id)?;
    }
    Ok(())
});

report!(TunnelState, self, out, {
    let mode = self.mode.label();
    let pinned = if self.public.pinned {
        " (set by the configuration file)"
    } else {
        ""
    };
    out.label("Public traffic", format_args!("{mode}{pinned}"))?;
    if self.off {
        out.label("Cloudflare Tunnel", "off (set by the configuration file)")?;
    }
    if let Some(tunnel) = &self.tunnel {
        out.label("Tunnel ID", &tunnel.id)?;
        if let Some(owner) = &tunnel.owner {
            out.label("Tunnel name", &owner.name)?;
            out.label("DNS provider", &owner.provider)?;
            out.label("Cloudflare account", &owner.account_id)?;
        }
        if tunnel.owner.is_none() || tunnel.source == TunnelSource::Missing {
            out.label(
                "Credentials",
                match tunnel.source {
                    TunnelSource::Configured => "configuration file",
                    TunnelSource::Stored => "imported",
                    TunnelSource::Missing => "removed during key recovery",
                },
            )?;
        }
        out.label("Status", &tunnel.message)?;
    }
    if let Some(saved) = &self.overridden {
        out.label(
            "Saved tunnel",
            format_args!("{} ({})", saved.id, saved.message),
        )?;
    }
    Ok(())
});

report!(Addresses, self, out, {
    let source = |source: SettingSource| match source {
        SettingSource::Configured => " (set by the configuration file)",
        SettingSource::Changed | SettingSource::Default => "",
    };
    out.label(
        "Dashboard",
        format_args!("{}{}", self.public_url, source(self.public_url_source)),
    )?;
    if let Some(moved) = &self.dashboard_move {
        out.label(
            "Pending move",
            format_args!(
                "from {} to {}, until an administrator signs in or confirms with a passkey there. To undo it, run `sudo piquelctl addresses rollback` on the host.",
                moved.from, moved.to
            ),
        )?;
    }
    out.label(
        "MCP endpoint",
        format_args!("{}/api/v1/mcp", self.public_url),
    )?;
    match &self.mcp_hostname {
        Some(hostname) => out.label(
            "Public MCP endpoint",
            format_args!(
                "https://{hostname}/api/v1/mcp{}",
                source(self.mcp_hostname_source)
            ),
        ),
        None => out.label("Public MCP endpoint", "none"),
    }?;
    match self.webhook_url() {
        Some(url) => out.label(
            "Webhook URL",
            format_args!("{url}{}", source(self.webhook_hostname_source)),
        )?,
        None => out.label("Webhook URL", "none")?,
    }
    if let Some(readiness) = self.webhook_readiness() {
        out.label("Webhook delivery", readiness)?;
    }
    Ok(())
});

report!(AddressesChange, self, out, {
    self.addresses.render_human(out)?;
    out.line(self.summary())
});

report!(DashboardMovePlan, self, out, {
    out.label("From", &self.from)?;
    out.label("To", &self.to)?;
    for account in &self.accounts {
        out.label(
            "Account",
            format_args!("{account} needs a passkey at the new address"),
        )?;
    }
    for dependency in &self.dependencies {
        out.label("Also", dependency.advice())?;
    }
    out.line("piqueld restarts at the new address.")
});

report!(once DashboardMoveStarted, self, out, {
    self.plan.render_human(out)?;
    out.label("Enrollment link", &self.enrollment_url)?;
    out.line(
        "Once piqueld restarts, open the enrollment link to add a passkey at the new address, and sign in there with it: the move stays pending until an administrator does. To undo it, run `sudo piquelctl addresses rollback` on the host. Other accounts need an enrollment link each: `piquelctl account enroll <ACCOUNT>`.",
    )
});

report!(DashboardRollback, self, out, {
    out.label("From", &self.from)?;
    out.label("To", &self.to)?;
    out.line(if self.restart {
        "Rolled back. piqueld restarts at the previous address."
    } else {
        "Rolled back the saved address. The configuration file still sets the dashboard's address."
    })
});

report!(TailscaleOverview, self, out, {
    for capability in &self.capabilities {
        out.line(format_args!(
            "{:<12}  {}: {}",
            capability.state.as_str(),
            capability.id.label(),
            capability.message
        ))?;
        if let Some(step) = &capability.next_step {
            out.value("              ")?;
            out.label("Next step", step)?;
        }
    }
    out.line("")?;
    self.dashboard.render_human(out)?;
    self.services.render_human(out)
});

report!(TailnetStatus, self, out, {
    if let Some(program) = self.missing_program {
        out.label(
            "Tailscale",
            format_args!("piqueld can't run {program}. {}", TailscaleProgram::INSTALL),
        )?;
        if self.state == BackendState::Failed {
            return Ok(());
        }
    }
    if self.turned_off() {
        return out.label("Tailnet node", &self.message);
    }
    if !self.enabled {
        return out.line("No tailnet node is connected.");
    }
    match &self.dns_name {
        None => {
            out.label(
                "Tailnet node",
                format_args!("{} ({})", self.message, self.state),
            )?;
            if let Some(url) = &self.login_url {
                out.label("Login URL", url)?;
            }
        }
        Some(name) => {
            out.label(
                "Tailnet node",
                format_args!(
                    "{} ({}, certificate expires at {})",
                    self.url.as_deref().unwrap_or(name),
                    self.state,
                    self.certificate_expires_at_ms
                        .map_or_else(|| "unknown".into(), |at| Timestamp(at).to_string()),
                ),
            )?;
            if !self.healthy {
                out.label("Tailnet problem", &self.message)?;
            } else if !self.public_url_matches {
                out.label("Passkeys", &self.message)?;
            }
        }
    }
    if self.source == SettingSource::Configured {
        out.label("Set by", "the configuration file's [tailscale]")?;
    }
    Ok(())
});

report!(PublicDns, self, out, {
    let addresses = join_or(
        &self.addresses,
        "none: direct public routes' A and AAAA records are yours to keep",
    );
    out.label(
        "Public addresses",
        format_args!("{addresses}{}", saved_or_set(self.source)),
    )?;
    if let Some(overridden) = &self.overridden {
        out.label(
            "Saved addresses",
            format_args!(
                "{} (unused while the configuration file sets them)",
                join_or(overridden, "none")
            ),
        )?;
    }
    let published = match self.public_traffic {
        PublicTraffic::Direct => "",
        PublicTraffic::Off | PublicTraffic::Tunnel => ", so the addresses aren't published",
    };
    out.label(
        "Public traffic",
        format_args!("{}{published}", self.public_traffic.label()),
    )?;
    for candidate in &self.candidates {
        out.label(
            "Suggested",
            format_args!("{}: {}", candidate.address, candidate.scope.advice()),
        )?;
    }
    Ok(())
});

/// How a report marks a value saved through the API, or set by the
/// configuration file; a default one goes unmarked.
const fn saved_or_set(source: SettingSource) -> &'static str {
    match source {
        SettingSource::Configured => " (set by the configuration file)",
        SettingSource::Changed => " (saved)",
        SettingSource::Default => "",
    }
}

report!(AcmeAccount, self, out, {
    out.label(
        "ACME directory",
        format_args!("{}{}", self.directory, saved_or_set(self.directory_source)),
    )?;
    out.label(
        "ACME email",
        format_args!(
            "{}{}",
            self.email.as_deref().unwrap_or("none"),
            saved_or_set(self.email_source)
        ),
    )?;
    if let Some(saved) = &self.overridden {
        out.label("Saved, unused", saved.describe())?;
    }
    out.label(
        "Certificates",
        format_args!("{} ({} failing)", self.certificates, self.failing),
    )
});

report!(PublicDnsPreview, self, out, {
    out.label(
        "Public traffic",
        format_args!("{}", self.public_traffic.label()),
    )?;
    for hostname in &self.hostnames {
        let records = match (hostname.change, hostname.current.is_empty()) {
            (RecordChange::Update | RecordChange::Conflict, false) => format!(
                ": {} -> {}",
                hostname.current.join(", "),
                join_or(&hostname.desired, "none")
            ),
            _ if hostname.desired.is_empty() => String::new(),
            _ => format!(": {}", hostname.desired.join(", ")),
        };
        out.label(
            &hostname.hostname,
            format_args!("{}{records}. {}", hostname.change, hostname.message),
        )?;
    }
    if self.hostnames.is_empty() && self.hidden == 0 {
        out.line("No public hostname is served.")?;
    }
    if let Some(note) = self.hidden_note() {
        out.line(note)?;
    }
    for warning in &self.warnings {
        out.label("Warning", warning)?;
    }
    Ok(())
});

report!(DnsProviders, self, out, {
    if self.pinned {
        out.label(
            "Stored DNS providers",
            "unused: the configuration file lists DNS providers, which piqueld uses instead",
        )?;
    }
    for (index, provider) in self.file.iter().enumerate() {
        out.label(
            "DNS provider",
            format_args!(
                "{}: {}{}{} (read-only)",
                provider.name.as_ref().map_or_else(
                    || format!("Configuration #{}", index + 1),
                    |name| format!("{name}, in the configuration file"),
                ),
                provider.kind,
                region(provider.endpoint),
                manages_records(provider.manage_records),
            ),
        )?;
    }
    if !self.configured() {
        out.line("No DNS providers.")?;
    }
    for account in &self.accounts {
        crate::output::Report::render_human(account, out)?;
        if self.pins(&account.name) {
            out.label(
                "Unused",
                "the configuration file sets a provider of this name",
            )?;
        }
    }
    Ok(())
});

report!(DnsProviderAccount, self, out, {
    out.label(
        "DNS provider",
        format_args!(
            "{}: {}{}{} (changed at {})",
            self.name,
            self.kind,
            region(self.endpoint),
            manages_records(self.manage_records),
            Timestamp(self.updated_at_ms),
        ),
    )
});

report!(DaemonStats, self, out, {
    let unavailable = || "unavailable on this host".to_owned();
    out.label("Measured", Timestamp(self.sampled_at_ms))?;
    out.label("Uptime", Uptime(Duration::from_secs(self.uptime_seconds)))?;
    out.label(
        "Memory",
        self.memory_bytes
            .map_or_else(unavailable, |bytes| format!("{} resident", Bytes(bytes))),
    )?;
    out.label(
        "CPU",
        match (self.cpu_percent, self.cpu_seconds) {
            (Some(percent), _) => {
                format!("{percent:.1}% of one core, averaged since the previous measurement")
            }
            (None, Some(_)) => "not measured yet; ask again in 5 seconds".to_owned(),
            (None, None) => unavailable(),
        },
    )?;
    out.label(
        "Database",
        format_args!(
            "{} (WAL {})",
            Bytes(self.database_bytes),
            Bytes(self.wal_bytes)
        ),
    )?;
    out.label(
        "Available disk",
        self.available_disk_bytes.map_or_else(unavailable, |bytes| {
            format!("{} on the data directory's filesystem", Bytes(bytes))
        }),
    )?;
    out.label("Retained events", self.events)?;
    out.label("Diagnostic occurrences", self.diagnostics)?;
    out.label(
        "Retained build output",
        Bytes::from_i64(self.build_output_bytes),
    )?;
    let oldest = |age: Option<i64>| {
        age.map_or_else(String::new, |age| {
            format!("; the oldest has waited {}", Elapsed::from_millis(age))
        })
    };
    out.label(
        "Operations",
        format_args!(
            "{} running, {} queued{}",
            self.running_operations,
            self.queued_operations,
            oldest(self.oldest_queued_operation_ms)
        ),
    )?;
    out.label(
        "Notification deliveries",
        format_args!(
            "{} awaiting a retry, {} failed{}",
            self.pending_deliveries,
            self.failed_deliveries,
            oldest(self.oldest_pending_delivery_ms)
        ),
    )?;
    out.label(
        "Database writes",
        format_args!(
            "{} waiting; {} waited {} in all",
            self.waiting_writes,
            self.write_waits,
            Elapsed(Duration::from_millis(self.write_wait_ms))
        ),
    )
});

report!(HostConfiguration, self, out, {
    for (index, (group, settings)) in self.groups.iter().enumerate() {
        if index > 0 {
            out.blank()?;
        }
        out.heading(&format!("{group} (configuration file only):"))?;
        for (setting, value) in settings {
            out.label(&format!("  {setting}"), value)?;
        }
    }
    let mut section = None;
    for setting in &self.settings {
        if section != Some(&setting.section) {
            if section.is_some() || !self.groups.is_empty() {
                out.blank()?;
            }
            out.heading(&format!("{}:", setting.section))?;
            section = Some(&setting.section);
        }
        out.label(
            &format!("  {}", setting.key),
            format_args!(
                "{} ({})",
                crate::settings::display_value(&setting.value),
                crate::settings::notes(setting).join(", ")
            ),
        )?;
    }
    Ok(())
});

/// How this CLI reaches the daemon, as `doctor` reports it.
#[derive(Serialize)]
pub(crate) struct Connection {
    /// `Unix socket <path>` or `TCP <url>`.
    pub(crate) endpoint: String,
    /// Where the endpoint came from, such as a profile.
    pub(crate) endpoint_source: String,
    /// Where the bearer token comes from, or `none`.
    pub(crate) credential: String,
}

/// `doctor`'s result: the connection, then the daemon's checks, which are
/// `null` when the daemon could not be asked. Each check shows its state, or
/// its status from an older daemon.
///
/// ```text
/// Endpoint: Unix socket /run/piqueld/piqueld.sock (built-in default)
/// Credential: none
/// ready         Public URL: https://ops.example.com answers from this host …
/// degraded      Tailnet node: …
///               Next step: …
/// unconfigured  Backups: …
/// ```
#[derive(Serialize)]
pub(crate) struct DoctorReport<'a> {
    /// How the CLI connected.
    pub(crate) connection: &'a Connection,
    /// The daemon's check results, when it answered.
    pub(crate) checks: Option<&'a [SystemCheck]>,
}
report!(DoctorReport<'_>, self, out, {
    let connection = self.connection;
    out.label(
        "Endpoint",
        format_args!("{} ({})", connection.endpoint, connection.endpoint_source),
    )?;
    out.label("Credential", &connection.credential)?;
    let Some(checks) = self.checks else {
        return Ok(());
    };
    out.line(
        "Reaching the daemon proves this connection, not that browsers can reach the public URL.",
    )?;
    for check in checks {
        out.line(format_args!(
            "{:<12}  {}: {}",
            check.state_label(),
            check.id.label(),
            check.message
        ))?;
        if let Some(step) = &check.next_step {
            out.value("              ")?;
            out.label("Next step", step)?;
        }
    }
    Ok(())
});

/// Effective connection profiles, as a `NAME  ENDPOINT` table marking the default.
#[derive(Serialize)]
pub(crate) struct ProfilesReport<'a> {
    /// The profiles to list.
    pub(crate) profiles: Vec<ProfileSummary<'a>>,
}
report!(ProfilesReport<'_>, self, out, {
    out.table(
        &self.profiles,
        "No profiles configured.",
        ["NAME", "ENDPOINT"],
        |profile| {
            let marker = if profile.default { "  (default)" } else { "" };
            [
                profile.name.to_string(),
                format!("{}{marker}", profile.endpoint),
            ]
        },
    )
});

report!(Overview, self, out, {
    out.label("As of", Timestamp(self.as_of_ms))?;
    out.label("Applications", self.applications)?;
    out.label("Environments", self.environments)?;
    out.label("Previews", self.previews)?;
    out.label("Active changes", self.active_count)?;
    out.label("Needs attention", self.problem_count)?;
    for item in &self.problems {
        out.line(format_args!(
            "{} / {}  {}  {}",
            item.application,
            item.environment,
            item.kind.label(),
            Timestamp(item.observed_at_ms)
        ))?;
        out.line(&item.reason)?;
        if let Some(operation) = &item.operation_id {
            out.label("Operation", operation)?;
        }
        if let Some(attempt) = item.attempt {
            out.label("Attempt", attempt)?;
        }
    }
    Ok(())
});
