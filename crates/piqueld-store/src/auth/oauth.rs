//! OAuth for agents: the authorization code an approval issues with its
//! agent, and the access and refresh tokens the code and each refresh
//! exchange for. Only hashes are stored. Codes, tokens and the agent's
//! liveness are checked together, so revoking or expiring the agent ends
//! both kinds of token at once.
use super::{Actor, Cascade, Issued, Store, StoreError, now_secs};
use sqlx::SqliteConnection;

/// The authorization code an OAuth approval issues with its new agent,
/// bound to the client, where it sends the person back, its PKCE challenge
/// and the resource its tokens are for.
pub struct NewAuthorizationCode<'a> {
    /// Hash of the code.
    pub code_hash: &'a str,
    /// The client's ID, also recorded on the agent.
    pub client_id: &'a str,
    /// Redirect URI the code was sent to, which its redemption must repeat.
    pub redirect_uri: &'a str,
    /// PKCE S256 code challenge.
    pub code_challenge: &'a str,
    /// The MCP endpoint's URL the tokens are bound to.
    pub resource: &'a str,
    /// When the code stops being redeemable, in Unix seconds.
    pub expires_at: i64,
}

impl NewAuthorizationCode<'_> {
    /// Records the client on agent `credential_id` and stores the code.
    pub(super) async fn insert(
        &self,
        db: &mut SqliteConnection,
        credential_id: &str,
    ) -> Result<(), StoreError> {
        sqlx::query!(
            "UPDATE auth_credentials SET oauth_client=?1 WHERE id=?2",
            self.client_id,
            credential_id
        )
        .execute(&mut *db)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!(
            "INSERT INTO auth_oauth_codes(code_hash,credential_id,client_id,redirect_uri,code_challenge,resource,expires_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            self.code_hash,
            credential_id,
            self.client_id,
            self.redirect_uri,
            self.code_challenge,
            self.resource,
            self.expires_at
        )
        .execute(&mut *db)
        .await
        .map_err(StoreError::constraint)?;
        Ok(())
    }
}

/// An unexpired authorization code of a live agent, as its redemption
/// read it.
pub struct AuthorizationCode {
    /// The client it was issued to.
    pub client_id: String,
    /// Where it was sent.
    pub redirect_uri: String,
    /// Its PKCE S256 code challenge.
    pub code_challenge: String,
    /// The resource its tokens are for.
    pub resource: String,
}

/// The hashes of a new access token and refresh token, and when the access
/// token expires. The refresh token lasts as long as its agent.
pub struct NewTokens<'a> {
    /// Hash of the access token.
    pub access_hash: &'a str,
    /// When the access token expires, in Unix seconds.
    pub access_expires_at: i64,
    /// Hash of the refresh token.
    pub refresh_hash: &'a str,
}

impl NewTokens<'_> {
    /// Stores both tokens for agent `credential_id`, bound to `resource`.
    /// The refresh token expires with the agent.
    async fn insert(
        &self,
        db: &mut SqliteConnection,
        credential_id: &str,
        resource: &str,
    ) -> Result<(), StoreError> {
        sqlx::query!(
            "INSERT INTO auth_oauth_tokens(token_hash,credential_id,kind,resource,expires_at) VALUES(?1,?3,'access',?4,?5),(?2,?3,'refresh',?4,(SELECT expires_at FROM auth_credentials WHERE id=?3))",
            self.access_hash,
            self.refresh_hash,
            credential_id,
            resource,
            self.access_expires_at
        )
        .execute(&mut *db)
        .await
        .map_err(StoreError::constraint)?;
        Ok(())
    }
}

impl Store {
    /// Redeems the authorization code hashed `code_hash` for `resource` and
    /// `tokens`, if it is unexpired, unspent, its agent is live, and `accept`
    /// accepts it. Codes are single-use: redeeming one marks it spent for the
    /// agent's lifetime, and presenting a spent code again revokes the agent
    /// and all its tokens (RFC 6749 §4.1.2). A refusal by `accept` also
    /// consumes the code and revokes the agent. Returns whether the tokens
    /// were stored.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn redeem_authorization_code(
        &self,
        code_hash: &str,
        resource: &str,
        accept: impl FnOnce(&AuthorizationCode) -> bool,
        tokens: &NewTokens<'_>,
    ) -> Result<bool, StoreError> {
        if !self.oauth_grant_known(code_hash, resource).await? {
            return Ok(false);
        }
        let now = now_secs();
        let mut tx = self.begin_immediate().await?;
        let row = sqlx::query!(
            r#"SELECT o.credential_id,o.client_id,o.redirect_uri,o.code_challenge,o.resource,o.spent FROM auth_oauth_codes o JOIN auth_credentials c ON c.id=o.credential_id WHERE o.code_hash=?1 AND o.resource=?2 AND o.expires_at>?3 AND c.expires_at>?3"#,
            code_hash,
            resource,
            now
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let Some(row) = row else {
            sqlx::query!(
                "DELETE FROM auth_oauth_codes WHERE code_hash=?1 AND resource=?2",
                code_hash,
                resource
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
            tx.commit().await.map_err(StoreError::database)?;
            return Ok(false);
        };
        if row.spent != 0 {
            let why = "its authorization code was presented a second time";
            self.revoke_compromised(tx, &row.credential_id, why).await?;
            return Ok(false);
        }
        let code = AuthorizationCode {
            client_id: row.client_id,
            redirect_uri: row.redirect_uri,
            code_challenge: row.code_challenge,
            resource: row.resource,
        };
        if !accept(&code) {
            let why = "its authorization code was presented with the wrong client, redirect URI, resource or PKCE verifier";
            self.revoke_compromised(tx, &row.credential_id, why).await?;
            return Ok(false);
        }
        sqlx::query!(
            "UPDATE auth_oauth_codes SET spent=1, expires_at=(SELECT expires_at FROM auth_credentials WHERE id=?3) WHERE code_hash=?1 AND resource=?2",
            code_hash,
            resource,
            row.credential_id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tokens
            .insert(&mut tx, &row.credential_id, &code.resource)
            .await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(true)
    }

    /// Exchanges the refresh token hashed `refresh_hash`, of a live agent
    /// issued to `client_id` for `resource`, for `tokens`, bound to the same
    /// resource, when `accept` accepts that resource. The old refresh token is
    /// then spent: presenting it again revokes the agent, since a refresh
    /// token used twice has leaked. Access tokens issued before keep working
    /// until they expire. Returns whether it was exchanged.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn refresh_tokens(
        &self,
        refresh_hash: &str,
        client_id: &str,
        resource: &str,
        accept: impl FnOnce(&str) -> bool,
        tokens: &NewTokens<'_>,
    ) -> Result<bool, StoreError> {
        if !self.oauth_grant_known(refresh_hash, resource).await? {
            return Ok(false);
        }
        let now = now_secs();
        let mut tx = self.begin_immediate().await?;
        let row = sqlx::query!(
            r#"SELECT t.credential_id,t.kind='spent' AS "spent!: bool",t.resource FROM auth_oauth_tokens t JOIN auth_credentials c ON c.id=t.credential_id WHERE t.token_hash=?1 AND t.kind IN ('refresh','spent') AND t.expires_at>?2 AND c.expires_at>?2 AND c.oauth_client=?3 AND t.resource=?4"#,
            refresh_hash,
            now,
            client_id,
            resource
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let Some(row) = row else {
            return Ok(false);
        };
        if row.spent {
            let why = "its spent refresh token was used again";
            self.revoke_compromised(tx, &row.credential_id, why).await?;
            return Ok(false);
        }
        if !accept(&row.resource) {
            return Ok(false);
        }
        sqlx::query!(
            "UPDATE auth_oauth_tokens SET kind='spent' WHERE token_hash=?1",
            refresh_hash
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tokens
            .insert(&mut tx, &row.credential_id, &row.resource)
            .await?;
        sqlx::query!(
            "UPDATE auth_credentials SET last_refreshed_at=?1 WHERE id=?2",
            now,
            row.credential_id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(true)
    }

    /// Whether `hash` is an authorization code's or a refresh token's for
    /// `resource`, spent or not, read without the write lock, so the public
    /// token endpoint refuses an unknown one without waiting for writers.
    ///
    /// # Errors
    /// Returns a storage error.
    async fn oauth_grant_known(&self, hash: &str, resource: &str) -> Result<bool, StoreError> {
        let mut tx = self.snapshot().await?;
        sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM auth_oauth_codes WHERE code_hash=?1 AND resource=?2) OR EXISTS(SELECT 1 FROM auth_oauth_tokens WHERE token_hash=?1 AND kind!='access' AND resource=?2) AS "known!: bool""#,
            hash,
            resource
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)
    }

    /// Revokes agent `credential_id` in `tx`, as `why` shows that someone
    /// who should not holds one of its OAuth grants, and commits it with
    /// the daemon's record of it.
    ///
    /// # Errors
    /// Returns a storage error.
    async fn revoke_compromised(
        &self,
        mut tx: crate::WriteTransaction<'_>,
        credential_id: &str,
        why: &str,
    ) -> Result<(), StoreError> {
        let roots = [Issued::Credential(credential_id)];
        let revoked = Self::revoke_on(&mut tx, &roots, Cascade::Yes).await?;
        let change = format!("credential {credential_id:?} revoked, as {why}: {revoked}");
        self.commit_access_change(tx, Actor::Daemon, Some(&change))
            .await
    }

    /// Deletes expired unredeemed authorization codes and access tokens.
    /// Spent codes and refresh tokens stay until their agent expires or is
    /// revoked.
    pub(super) async fn prune_oauth_on(
        db: &mut SqliteConnection,
        now: i64,
    ) -> Result<(), StoreError> {
        sqlx::query!("DELETE FROM auth_oauth_codes WHERE expires_at<=?1", now)
            .execute(&mut *db)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM auth_oauth_tokens WHERE expires_at<=?1", now)
            .execute(&mut *db)
            .await
            .map_err(StoreError::database)?;
        Ok(())
    }
}
