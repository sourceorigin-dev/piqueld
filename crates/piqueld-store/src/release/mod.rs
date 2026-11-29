//! Immutable releases, recorded when a tracking environment's preparation
//! succeeds. They belong to the application, so they outlive the environment
//! and deployments that recorded them.
use super::{Paging, Store, StoreError, new_id};
use piqueld_core::{
    ApplicationId, EnvironmentId, Release, ReleaseId,
    api::{Page, ReleasePromotion, ReleaseView},
    resource::ResolvedApplication,
};
use sqlx::SqliteConnection;

/// `releases` row shared by the listing and single-release queries.
struct ReleaseRow {
    /// Release ID.
    id: String,
    /// ID of the owning application.
    application_id: String,
    /// Hash of the release content.
    content_hash: String,
    /// Release, in JSON.
    release_json: String,
    /// When it was created, in Unix milliseconds.
    created_at_ms: i64,
}

impl ReleaseRow {
    /// Decodes the release, with every deployment that received it.
    async fn view(self, connection: &mut SqliteConnection) -> Result<ReleaseView, StoreError> {
        let release: Release =
            serde_json::from_str(&self.release_json).map_err(StoreError::corrupt)?;
        let promotions = sqlx::query!(
            r#"SELECT id AS "id!",environment_id,origin_json,created_at_ms FROM deployments WHERE release_id=?1 AND json_extract(origin_json,'$.type')!='build' ORDER BY id DESC"#,
            self.id
        )
        .fetch_all(connection)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|row| {
            Ok(ReleasePromotion {
                environment_id: EnvironmentId::parse(row.environment_id)
                    .map_err(StoreError::corrupt)?,
                deployment_id: row.id,
                origin: serde_json::from_str(&row.origin_json).map_err(StoreError::corrupt)?,
                created_at_ms: row.created_at_ms,
            })
        })
        .collect::<Result<_, StoreError>>()?;
        Ok(ReleaseView {
            id: ReleaseId::parse(self.id).map_err(StoreError::corrupt)?,
            application_id: ApplicationId::parse(self.application_id)
                .map_err(StoreError::corrupt)?,
            content_hash: piqueld_core::Sha256Digest::parse(self.content_hash)
                .map_err(StoreError::corrupt)?,
            created_at_ms: self.created_at_ms,
            fingerprint: release.fingerprint(),
            release,
            availability: None,
            promotions,
        })
    }
}

/// Where a page of [`Store::releases`] resumes, written `<created_at_ms>:<id>`:
/// after the release created at `created_at_ms` with ID `id`.
struct ReleaseCursor<'a> {
    /// Creation time of the page's last release.
    created_at_ms: i64,
    /// ID of the page's last release.
    id: &'a str,
}

impl<'a> ReleaseCursor<'a> {
    /// Reads a cursor [`Display`](std::fmt::Display) wrote.
    /// # Errors
    /// Returns `InvalidInput` without a time and a valid release ID.
    fn parse(cursor: &'a str) -> Result<Self, StoreError> {
        let (created, id) = cursor.split_once(':').ok_or(StoreError::InvalidInput)?;
        ReleaseId::parse(id).map_err(StoreError::invalid_input)?;
        Ok(Self {
            created_at_ms: created.parse().map_err(StoreError::invalid_input)?,
            id,
        })
    }
}

impl std::fmt::Display for ReleaseCursor<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.created_at_ms, self.id)
    }
}

impl Store {
    /// Records the release deployment `id`'s prepared `target` runs, when its
    /// environment records releases, and references it from the deployment.
    /// A preparation with the content of one of the application's releases
    /// shares it. Its creation time stays after the application's other
    /// releases even across a restart with the clock behind, so history
    /// pruning can keep the newest by it. Runs in the transaction that saves
    /// the prepared target.
    pub(super) async fn record_release_on(
        tx: &mut SqliteConnection,
        id: &str,
        environment: &EnvironmentId,
        target: &ResolvedApplication,
        now: i64,
    ) -> Result<(), StoreError> {
        let environment = Self::existing_environment_on(tx, environment.as_str()).await?;
        if !environment.environment.kind.records_releases() {
            return Ok(());
        }
        let Some(row) = sqlx::query!(
            "SELECT d.template_json,i.repository_commit FROM deployments d LEFT JOIN deployment_inputs i ON i.operation_id=d.id WHERE d.id=?1",
            id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(());
        };
        let template = serde_json::from_str(&row.template_json).map_err(StoreError::corrupt)?;
        let release = Release::new(template, row.repository_commit, target);
        let hash = release.content_hash();
        let (hash, json) = (
            hash.as_str(),
            serde_json::to_string(&release).map_err(StoreError::corrupt)?,
        );
        let (release_id, application) = (
            new_id("rel"),
            environment.environment.application_id.as_str(),
        );
        sqlx::query!(
            "INSERT INTO releases(id,application_id,content_hash,release_json,created_at_ms) VALUES(?1,?2,?3,?4,MAX(?5,(SELECT COALESCE(MAX(created_at_ms)+1,?5) FROM releases WHERE application_id=?2))) ON CONFLICT(application_id,content_hash) DO NOTHING",
            release_id,
            application,
            hash,
            json,
            now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!(
            "UPDATE deployments SET release_id=(SELECT id FROM releases WHERE application_id=?1 AND content_hash=?2) WHERE id=?3",
            application,
            hash,
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// The release environment `id`'s current runtime target runs, if any.
    /// # Errors
    /// Returns storage or decoding errors.
    pub async fn current_release(
        &self,
        id: &EnvironmentId,
    ) -> Result<Option<ReleaseId>, StoreError> {
        Ok(self
            .current_deployment(id)
            .await?
            .and_then(|current| current.release))
    }

    /// Lists an application's releases, newest first by creation time, then
    /// by highest ID.
    /// # Errors
    /// Returns storage, decoding, absence, or invalid cursor errors.
    pub async fn releases(
        &self,
        application: &ApplicationId,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<ReleaseView>, StoreError> {
        self.application(application).await?;
        let paging = Paging::new(limit)?;
        let (before_ms, before_id) = Paging::cursor(cursor)?
            .map(ReleaseCursor::parse)
            .transpose()?
            .map(|before| (before.created_at_ms, before.id))
            .unzip();
        let application = application.as_str();
        let mut snapshot = self.snapshot().await?;
        let mut rows = sqlx::query_as!(
            ReleaseRow,
            r#"SELECT id AS "id!",application_id,content_hash,release_json,created_at_ms FROM releases WHERE application_id=?1 AND (?2 IS NULL OR (created_at_ms,id)<(?2,?3)) ORDER BY created_at_ms DESC,id DESC LIMIT ?4"#,
            application,
            before_ms,
            before_id,
            paging.fetch
        )
        .fetch_all(&mut *snapshot)
        .await
        .map_err(StoreError::database)?;
        let next_cursor = paging.next_cursor(&mut rows, |row| {
            ReleaseCursor {
                created_at_ms: row.created_at_ms,
                id: &row.id,
            }
            .to_string()
        });
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(row.view(&mut snapshot).await?);
        }
        Ok(Page { items, next_cursor })
    }

    /// Reads release `id` of `application`; `NotFound` for another's.
    /// # Errors
    /// Returns storage, decoding, or absence errors.
    pub async fn release(
        &self,
        application: &ApplicationId,
        id: &ReleaseId,
    ) -> Result<ReleaseView, StoreError> {
        let mut snapshot = self.snapshot().await?;
        let (application, id) = (application.as_str(), id.as_str());
        sqlx::query_as!(
            ReleaseRow,
            r#"SELECT id AS "id!",application_id,content_hash,release_json,created_at_ms FROM releases WHERE id=?1 AND application_id=?2"#,
            id,
            application
        )
        .fetch_optional(&mut *snapshot)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?
        .view(&mut snapshot)
        .await
    }
}

#[cfg(test)]
mod tests;
