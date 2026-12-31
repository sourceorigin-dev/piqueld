//! The stored addresses piqueld serves itself at, chosen during onboarding,
//! `piquelctl setup` or in Settings, and read when the daemon starts: the
//! dashboard's origin (`auth.public_url`), the public MCP hostname
//! (`ingress.mcp_hostname`) and the webhook hostname
//! (`ingress.webhook_hostname`).
use crate::{Actor, Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::manifest::Hostname;
use sqlx::SqliteConnection;

/// The permission changing the stored addresses needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

/// The addresses piqueld serves itself at, as stored. `None` leaves an
/// address to its default.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Addresses {
    /// Private gateway hostname, mutually exclusive with `public_url`.
    pub dashboard_hostname: Option<Hostname>,
    /// Dashboard origin served directly. Both fields unset means localhost.
    pub public_url: Option<String>,
    /// The public hostname serving the MCP endpoint (`ingress.mcp_hostname`);
    /// `None` serves none.
    pub mcp_hostname: Option<Hostname>,
    /// The public hostname GitHub webhook deliveries arrive on
    /// (`ingress.webhook_hostname`); `None` serves none.
    pub webhook_hostname: Option<Hostname>,
}

impl Addresses {
    /// The chosen dashboard origin, or none for localhost.
    #[must_use]
    pub fn origin(&self) -> Option<String> {
        self.dashboard_hostname
            .as_ref()
            .map(|host| format!("https://{host}"))
            .or_else(|| self.public_url.clone())
    }

    /// The dashboard origin's domain, if it has one.
    #[must_use]
    pub(crate) fn website(&self) -> Option<Hostname> {
        let origin = url::Url::parse(&self.origin()?).ok()?;
        Hostname::parse_canonical(origin.domain()?).ok()
    }

    /// The hostnames whose address changed from `previous`: the dashboard
    /// origin's domain, if it has one, the MCP hostname and the webhook
    /// hostname. An unchanged
    /// address adds none, even one the configuration file overrides.
    fn added_hostnames(&self, previous: &Self) -> Vec<Hostname> {
        let website = (self.origin() != previous.origin())
            .then(|| self.website())
            .flatten();
        let mcp = (self.mcp_hostname != previous.mcp_hostname)
            .then(|| self.mcp_hostname.clone())
            .flatten();
        let webhooks = (self.webhook_hostname != previous.webhook_hostname)
            .then(|| self.webhook_hostname.clone())
            .flatten();
        website.into_iter().chain(mcp).chain(webhooks).collect()
    }

    /// Describes what changed from `previous`, a sentence per address, or
    /// `None` when nothing did.
    fn changes(&self, previous: &Self) -> Option<String> {
        let origin = self.origin();
        let public_url = (origin != previous.origin()).then(|| {
            origin.map_or_else(
                || "The dashboard address was reset to localhost.".to_owned(),
                |url| format!("The dashboard address was set to {url}."),
            )
        });
        let mcp_hostname = (self.mcp_hostname != previous.mcp_hostname).then(|| {
            self.mcp_hostname.as_ref().map_or_else(
                || "The MCP hostname was removed.".to_owned(),
                |hostname| format!("The MCP hostname was set to {hostname}."),
            )
        });
        let webhook_hostname = (self.webhook_hostname != previous.webhook_hostname).then(|| {
            self.webhook_hostname.as_ref().map_or_else(
                || "The webhook hostname was removed.".to_owned(),
                |hostname| format!("The webhook hostname was set to {hostname}."),
            )
        });
        let changes: Vec<_> = public_url
            .into_iter()
            .chain(mcp_hostname)
            .chain(webhook_hostname)
            .collect();
        (!changes.is_empty()).then(|| changes.join(" "))
    }
}

impl Store {
    /// The stored addresses, each `None` when none has been saved.
    ///
    /// # Errors
    /// Returns storage errors, or a corruption error for an unparsable
    /// stored hostname.
    pub async fn addresses(&self) -> Result<Addresses, StoreError> {
        Self::load_addresses(&self.pool).await
    }

    /// Checks that [`Self::set_addresses`] would accept `addresses` from
    /// `actor`, in an immediate transaction it rolls back, so it writes
    /// nothing.
    ///
    /// # Errors
    /// Returns refusal, hostname-conflict or database errors.
    pub async fn check_addresses(
        &self,
        actor: Actor<'_>,
        addresses: &Addresses,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let previous = Self::load_addresses(&mut *tx).await?;
        Self::claim_addresses_on(&mut tx, actor, addresses, &previous).await
    }

    /// Reserves the hostnames of the addresses that `addresses` change from
    /// `previous` (see [`Self::claim_installation_hostnames_on`]).
    async fn claim_addresses_on(
        connection: &mut SqliteConnection,
        actor: Actor<'_>,
        addresses: &Addresses,
        previous: &Addresses,
    ) -> Result<(), StoreError> {
        Self::claim_installation_hostnames_on(
            connection,
            actor,
            addresses.added_hostnames(previous),
        )
        .await
    }

    /// Saves `addresses` as the stored addresses, which the author's actor
    /// needs `settings:manage` for, checked in the same transaction, which
    /// also reserves the hostnames they add for the installation; if an
    /// application route overlaps one, nothing is saved. When
    /// `setup_secret_hash` is set, rotates `auth_setup.secret_hash`
    /// atomically and returns `Ok(false)` without writing if the first
    /// account already exists. Records an `addresses_changed` security event
    /// and the change in the audit trail when an address changed.
    ///
    /// # Errors
    /// Returns refusal, hostname-conflict or database errors.
    pub async fn set_addresses(
        &self,
        author: impl Into<Author<'_>>,
        addresses: &Addresses,
        setup_secret_hash: Option<&str>,
    ) -> Result<bool, StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        if let Some(hash) = setup_secret_hash {
            let rotated = sqlx::query!(
                "UPDATE auth_setup SET secret_hash=?1 WHERE singleton=1 AND initialized=0",
                hash
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::constraint)?
            .rows_affected();
            if rotated == 0 {
                return Ok(false);
            }
        }
        let previous = Self::load_addresses(&mut *tx).await?;
        let change = addresses.changes(&previous);
        Self::write_addresses_on(&mut tx, actor, addresses, &previous, change.as_deref()).await?;
        author
            .commit_recorded(tx, change.as_deref(), (None, None))
            .await?;
        Ok(true)
    }

    /// Saves `addresses` over `previous`, reserving the hostnames they add
    /// for the installation, and raises an `addresses_changed` security
    /// event saying `change`, if any.
    async fn write_addresses_on(
        tx: &mut SqliteConnection,
        actor: Actor<'_>,
        addresses: &Addresses,
        previous: &Addresses,
        change: Option<&str>,
    ) -> Result<(), StoreError> {
        Self::claim_addresses_on(&mut *tx, actor, addresses, previous).await?;
        if *addresses == Addresses::default() {
            sqlx::query!("DELETE FROM addresses")
                .execute(&mut *tx)
                .await
                .map_err(StoreError::database)?;
        } else {
            let now = now_ms();
            let dashboard_hostname = addresses.dashboard_hostname.as_ref().map(Hostname::as_str);
            let mcp_hostname = addresses.mcp_hostname.as_ref().map(Hostname::as_str);
            let webhook_hostname = addresses.webhook_hostname.as_ref().map(Hostname::as_str);
            sqlx::query!(
                "INSERT INTO addresses(id,public_url,mcp_hostname,created_at_ms,updated_at_ms,dashboard_hostname,webhook_hostname)
                VALUES(1,?1,?2,?3,?3,?4,?5)
                ON CONFLICT(id) DO UPDATE SET public_url=excluded.public_url,
                dashboard_hostname=excluded.dashboard_hostname,
                mcp_hostname=excluded.mcp_hostname,webhook_hostname=excluded.webhook_hostname,
                updated_at_ms=excluded.updated_at_ms",
                addresses.public_url,
                mcp_hostname,
                now,
                dashboard_hostname,
                webhook_hostname,
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        }
        if let Some(message) = change {
            Self::security_event_on(
                &mut *tx,
                SecurityEvent::AddressesChanged,
                None,
                message,
                actor.attribution(),
            )
            .await?;
        }
        Ok(())
    }

    /// Reads the stored addresses through `db`.
    async fn load_addresses<'e>(
        db: impl sqlx::SqliteExecutor<'e>,
    ) -> Result<Addresses, StoreError> {
        let Some(row) = sqlx::query!(
            "SELECT public_url, mcp_hostname, dashboard_hostname, webhook_hostname FROM addresses"
        )
        .fetch_optional(db)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(Addresses::default());
        };
        Ok(Addresses {
            public_url: row.public_url,
            dashboard_hostname: Self::stored_hostname(row.dashboard_hostname)?,
            mcp_hostname: Self::stored_hostname(row.mcp_hostname)?,
            webhook_hostname: Self::stored_hostname(row.webhook_hostname)?,
        })
    }

    /// Parses a stored address's hostname.
    fn stored_hostname(hostname: Option<String>) -> Result<Option<Hostname>, StoreError> {
        hostname
            .map(|hostname| Hostname::parse(hostname).map_err(StoreError::corrupt))
            .transpose()
    }
}

mod moves;
pub use moves::DashboardMove;

#[cfg(test)]
mod tests;
