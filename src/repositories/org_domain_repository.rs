/// Organization Domain Repository
///
/// Data access layer for organization domain verification records, used for
/// just-in-time (JIT) provisioning: users whose email domain matches a
/// verified org domain are auto-joined to that organization on sign-in.
///
/// Distinct from `CustomDomainRepository`, which handles vanity link domains.
use crate::models::{OrgDomain, Organization};
use crate::utils::now_timestamp;
use worker::Result;
use worker::d1::D1Database;

pub struct OrgDomainRepository;

impl OrgDomainRepository {
    pub const fn new() -> Self {
        Self
    }

    /// Get an org domain record by domain name.
    /// Prioritizes the verified record if multiple orgs have challenged the same domain.
    pub async fn get_by_domain(&self, db: &D1Database, domain: &str) -> Result<Option<OrgDomain>> {
        let stmt = db.prepare(
            "SELECT id, org_id, domain, verification_method, verification_token, is_verified, created_at, verified_at
             FROM org_domains WHERE domain = ?1 ORDER BY is_verified DESC LIMIT 1",
        );
        stmt.bind(&[domain.into()])?.first::<OrgDomain>(None).await
    }

    /// Find an organization by one of its verified domains.
    pub async fn get_org_by_verified_domain(
        &self,
        db: &D1Database,
        domain: &str,
    ) -> Result<Option<Organization>> {
        let stmt = db.prepare(
            "SELECT o.* FROM organizations o
             JOIN org_domains od ON o.id = od.org_id
             WHERE od.domain = ?1 AND od.is_verified = 1",
        );
        stmt.bind(&[domain.into()])?
            .first::<Organization>(None)
            .await
    }

    /// List all domains for an organization.
    pub async fn list_by_org(&self, db: &D1Database, org_id: &str) -> Result<Vec<OrgDomain>> {
        let stmt = db.prepare(
            "SELECT id, org_id, domain, verification_method, verification_token, is_verified, created_at, verified_at
             FROM org_domains WHERE org_id = ?1 ORDER BY created_at DESC",
        );
        let results = stmt.bind(&[org_id.into()])?.all().await?;
        results.results::<OrgDomain>()
    }

    /// Add a new (unverified) domain challenge to an organization.
    ///
    /// Multiple orgs may hold concurrent pending challenges for the same
    /// domain — verification is scoped to the exact row/token, and the unique
    /// index on verified domains guarantees only one org can ever win.
    pub async fn add_challenge(
        &self,
        db: &D1Database,
        org_id: &str,
        domain: &str,
        token: &str,
    ) -> Result<OrgDomain> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_timestamp();
        let normalized_domain = domain.to_lowercase();

        let stmt = db.prepare(
            "INSERT INTO org_domains (id, org_id, domain, verification_method, verification_token, is_verified, created_at)
             VALUES (?1, ?2, ?3, 'dns', ?4, 0, ?5)",
        );
        stmt.bind(&[
            id.clone().into(),
            org_id.into(),
            normalized_domain.clone().into(),
            token.into(),
            (now as f64).into(),
        ])?
        .run()
        .await?;

        Ok(OrgDomain {
            id,
            org_id: org_id.to_string(),
            domain: normalized_domain,
            verification_method: "dns".to_string(),
            verification_token: Some(token.to_string()),
            is_verified: false,
            created_at: now,
            verified_at: None,
        })
    }

    /// Mark a specific challenge row as verified, atomically scoped by row id,
    /// token, and pending state. Returns `Ok(true)` when the row was updated.
    ///
    /// The partial unique index on verified domains makes concurrent
    /// cross-org verification fail with a `UNIQUE` constraint error here —
    /// callers translate that into a conflict response.
    ///
    /// # Errors
    ///
    /// Returns an error if the operation cannot be completed.
    pub async fn mark_verified(&self, db: &D1Database, id: &str, token: &str) -> Result<bool> {
        let now = now_timestamp();
        let stmt = db.prepare(
            "UPDATE org_domains SET is_verified = 1, verified_at = ?1
             WHERE id = ?2 AND verification_token = ?3 AND is_verified = 0",
        );
        let result = stmt
            .bind(&[(now as f64).into(), id.into(), token.into()])?
            .run()
            .await?;
        let changes = result.meta()?.and_then(|m| m.changes).unwrap_or(0);
        Ok(changes > 0)
    }

    /// Delete a domain from an organization.
    pub async fn delete(&self, db: &D1Database, org_id: &str, domain: &str) -> Result<()> {
        let stmt = db.prepare("DELETE FROM org_domains WHERE org_id = ?1 AND domain = ?2");
        stmt.bind(&[org_id.into(), domain.into()])?.run().await?;
        Ok(())
    }
}
