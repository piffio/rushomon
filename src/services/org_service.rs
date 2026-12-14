/// Org service - Business logic for organization operations
///
/// Handles org limit enforcement and member limit checks.
/// Orchestrates `BillingRepository` and `OrgRepository`.
use crate::models::{OrgDomain, OrgMember, Organization, Tier};
use crate::repositories::{
    BillingRepository, CustomDomainRepository, LinkRepository, OrgDomainRepository, OrgRepository,
};
use crate::utils::AppError;
use chrono::Datelike;
use worker::d1::D1Database;
use worker::kv::KvStore;

/// Org-level settings (defaults applied to new links)
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct OrgSettings {
    pub forward_query_params: bool,
    pub exclude_ambiguous_chars: bool,
}

/// Maximum number of org domains (verified or pending) per organization.
/// Pending domains can trigger external DNS lookups on list, so the count
/// must stay bounded.
pub const MAX_ORG_DOMAINS_PER_ORG: usize = 10;

/// Service for organization-related business logic
#[derive(Default)]
pub struct OrgService;

impl OrgService {
    pub const fn new() -> Self {
        Self
    }

    /// Check whether the user's billing account has capacity to create another organization.
    ///
    /// Uses the highest-tier BA the user owns (not the `users.org_id` pivot) so that a
    /// user who received a BA transfer sees the correct limits immediately.
    ///
    /// Returns `Err(AppError::Forbidden)` if the org limit for their tier has been reached.
    /// Returns `Err(AppError::Internal)` if no billing account is found.
    pub async fn check_org_limit(&self, db: &D1Database, user_id: &str) -> Result<(), AppError> {
        let billing_repo = BillingRepository::new();
        let billing_account = billing_repo
            .get_owned_by_user(db, user_id)
            .await?
            .ok_or_else(|| AppError::Internal("No billing account found".to_string()))?;

        let tier = Tier::from_str_value(&billing_account.tier).unwrap_or(Tier::Free);
        let limits = tier.limits();

        if let Some(max_orgs) = limits.max_orgs {
            let orgs_in_billing_account = billing_repo.count_orgs(db, &billing_account.id).await?;
            if orgs_in_billing_account >= max_orgs {
                return Err(AppError::Forbidden(format!(
                    "Organization limit reached ({orgs_in_billing_account}/{max_orgs}). Upgrade your plan to create more organizations."
                )));
            }
        }

        Ok(())
    }

    /// Check whether an org has capacity for a new member (considering pending invitations).
    ///
    /// Returns `Err(AppError::Forbidden)` if the member limit for the org's tier has been reached.
    pub async fn check_member_limit(&self, db: &D1Database, org_id: &str) -> Result<(), AppError> {
        let repo = OrgRepository::new();
        let billing_repo = BillingRepository::new();

        let org = repo
            .get_by_id(db, org_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Organization not found".to_string()))?;

        let tier = if let Some(ref ba_id) = org.billing_account_id {
            if let Ok(Some(ba)) = billing_repo.get_by_id(db, ba_id).await {
                Tier::from_str_value(&ba.tier).unwrap_or(Tier::Free)
            } else {
                Tier::Free
            }
        } else {
            Tier::Free
        };

        let limits = tier.limits();

        if let Some(max_members) = limits.max_members {
            let current_members = repo.count_members(db, org_id).await?;
            let pending_invites = repo.count_pending_invitations(db, org_id).await?;
            if current_members + pending_invites >= max_members {
                return Err(AppError::Forbidden(format!(
                    "Member limit reached ({}/{})",
                    current_members + pending_invites,
                    max_members
                )));
            }
        }

        Ok(())
    }

    /// Get the effective billing tier for an organization.
    ///
    /// Looks up the billing account linked to the org and returns its tier.
    /// Returns `Tier::Free` if no billing account is found.
    pub async fn get_org_tier(&self, db: &D1Database, org: &Organization) -> Tier {
        let billing_repo = BillingRepository::new();
        if let Some(ref billing_account_id) = org.billing_account_id
            && let Ok(Some(billing_account)) = billing_repo.get_by_id(db, billing_account_id).await
        {
            return Tier::from_str_value(&billing_account.tier).unwrap_or(Tier::Free);
        }
        Tier::Free
    }

    /// List all organizations a user belongs to, enriched with billing tier.
    ///
    /// Returns a JSON-serializable list of org summaries including tier, role, and `joined_at`.
    pub async fn list_user_orgs_with_tier(
        &self,
        db: &D1Database,
        user_id: &str,
    ) -> Result<Vec<serde_json::Value>, AppError> {
        let repo = OrgRepository::new();
        let billing_repo = BillingRepository::new();
        let orgs = repo.get_user_orgs(db, user_id).await?;

        let mut result = Vec::with_capacity(orgs.len());
        for org in orgs {
            let (tier, billing_account_id) = if let Ok(Some(org_details)) =
                repo.get_by_id(db, &org.id).await
            {
                let ba_id = org_details.billing_account_id.clone();
                let tier = if let Some(ref billing_account_id) = org_details.billing_account_id {
                    if let Ok(Some(ba)) = billing_repo.get_by_id(db, billing_account_id).await {
                        ba.tier
                    } else {
                        "free".to_string()
                    }
                } else {
                    "free".to_string()
                };
                (tier, ba_id)
            } else {
                ("free".to_string(), None)
            };

            result.push(serde_json::json!({
                "id": org.id,
                "name": org.name,
                "tier": tier,
                "role": org.role,
                "joined_at": org.joined_at,
                "billing_account_id": billing_account_id,
            }));
        }
        Ok(result)
    }

    // ─── Membership Guards ────────────────────────────────────────────────────

    /// Verify user is an owner or admin of the org.
    ///
    /// Returns Ok(member) on success, Err(Forbidden) if member but wrong role,
    /// Err(NotFound) if not a member.
    pub async fn require_owner_or_admin(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
        forbidden_msg: &str,
    ) -> Result<OrgMember, AppError> {
        let repo = OrgRepository::new();
        let member = repo.get_member(db, org_id, user_id).await?;
        match member {
            Some(m) if m.role == "owner" || m.role == "admin" => Ok(m),
            Some(_) => Err(AppError::Forbidden(forbidden_msg.to_string())),
            None => Err(AppError::NotFound("Organization not found".to_string())),
        }
    }

    /// Verify user is an owner of the org.
    ///
    /// Returns Ok(member) on success, Err(Forbidden) if member but not owner,
    /// Err(NotFound) if not a member.
    pub async fn require_owner(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
        forbidden_msg: &str,
    ) -> Result<OrgMember, AppError> {
        let repo = OrgRepository::new();
        let member = repo.get_member(db, org_id, user_id).await?;
        match member {
            Some(m) if m.role == "owner" => Ok(m),
            Some(_) => Err(AppError::Forbidden(forbidden_msg.to_string())),
            None => Err(AppError::NotFound("Organization not found".to_string())),
        }
    }

    // ─── Member Management ────────────────────────────────────────────────────

    /// Remove a member from an org, enforcing role-based permission rules.
    ///
    /// Rules:
    /// - Any member may remove themselves (self-removal).
    /// - Owners may remove anyone.
    /// - Admins may remove regular members only (not owners or other admins).
    /// - Regular members may only perform self-removal.
    /// - The last owner of an org cannot be removed.
    pub async fn remove_member(
        &self,
        db: &D1Database,
        org_id: &str,
        requester_id: &str,
        target_user_id: &str,
    ) -> Result<(), AppError> {
        let repo = OrgRepository::new();

        let requester = repo
            .get_member(db, org_id, requester_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Organization not found".to_string()))?;

        let target = repo
            .get_member(db, org_id, target_user_id)
            .await?
            .ok_or_else(|| {
                AppError::NotFound("Member not found in this organization".to_string())
            })?;

        let is_self_removal = target_user_id == requester_id;

        if !is_self_removal {
            match requester.role.as_str() {
                "owner" => {}
                "admin" => {
                    if target.role == "owner" {
                        return Err(AppError::Forbidden(
                            "Admins cannot remove owners".to_string(),
                        ));
                    }
                    if target.role == "admin" {
                        return Err(AppError::Forbidden(
                            "Admins cannot remove other admins".to_string(),
                        ));
                    }
                }
                _ => {
                    return Err(AppError::Forbidden(
                        "Only org owners and admins can remove members".to_string(),
                    ));
                }
            }
        }

        if target.role == "owner" {
            let owner_count = repo.count_owners(db, org_id).await?;
            if owner_count <= 1 {
                return Err(AppError::BadRequest(
                    "Cannot remove the last owner. Transfer ownership first.".to_string(),
                ));
            }
        }

        repo.remove_member(db, org_id, target_user_id).await?;

        // Tombstone: record the removal so domain-based JIT provisioning does
        // not silently re-add the user on their next sign-in. Owners/admins
        // can lift the block explicitly; a new invitation also overrides it.
        if let Ok(Some(target_user)) = crate::repositories::UserRepository::new()
            .get_user_by_id(db, target_user_id)
            .await
            && let Err(e) = repo
                .add_exclusion(db, org_id, target_user_id, &target_user.email, requester_id)
                .await
        {
            worker::console_log!(
                "{}",
                serde_json::json!({
                    "event": "member_exclusion_record_failed",
                    "org_id": org_id,
                    "level": "warn",
                    "error": e.to_string(),
                })
            );
        }
        Ok(())
    }

    /// Update a member's role within an org, enforcing role-based permission rules.
    ///
    /// Rules:
    /// - The `new_role` must be 'member' or 'admin' — 'owner' cannot be assigned via this endpoint.
    /// - Requester must be an owner or admin of the org.
    /// - A requester cannot change their own role.
    /// - Admins can only change the role of regular members (not owners or other admins).
    /// - Owners can change the role of any non-owner member (admin ↔ member).
    pub async fn update_member_role(
        &self,
        db: &D1Database,
        org_id: &str,
        requester_id: &str,
        target_user_id: &str,
        new_role: &str,
    ) -> Result<(), AppError> {
        if new_role != "member" && new_role != "admin" {
            return Err(AppError::BadRequest(
                "Role must be 'member' or 'admin'. Ownership transfer is not supported via this endpoint.".to_string(),
            ));
        }

        if requester_id == target_user_id {
            return Err(AppError::Forbidden(
                "Cannot change your own role".to_string(),
            ));
        }

        let repo = OrgRepository::new();

        let requester = repo
            .get_member(db, org_id, requester_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Organization not found".to_string()))?;

        if requester.role != "owner" && requester.role != "admin" {
            return Err(AppError::Forbidden(
                "Only org owners and admins can change member roles".to_string(),
            ));
        }

        let target = repo
            .get_member(db, org_id, target_user_id)
            .await?
            .ok_or_else(|| {
                AppError::NotFound("Member not found in this organization".to_string())
            })?;

        if target.role == "owner" {
            return Err(AppError::Forbidden(
                "Cannot change an owner's role. Transfer ownership is not supported via this endpoint.".to_string(),
            ));
        }

        if requester.role == "admin" && target.role == "admin" {
            return Err(AppError::Forbidden(
                "Admins cannot change the role of other admins".to_string(),
            ));
        }

        repo.update_member_role(db, org_id, target_user_id, new_role)
            .await?;
        Ok(())
    }

    // ─── Org Settings ─────────────────────────────────────────────────────────

    /// Get org settings with membership check.
    pub async fn get_org_settings(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
    ) -> Result<OrgSettings, AppError> {
        let repo = OrgRepository::new();
        if repo.get_member(db, org_id, user_id).await?.is_none() {
            return Err(AppError::NotFound("Organization not found".to_string()));
        }
        Ok(OrgSettings {
            forward_query_params: repo.get_forward_query_params(db, org_id).await?,
            exclude_ambiguous_chars: repo.get_exclude_ambiguous_chars(db, org_id).await?,
        })
    }

    /// Update org settings with owner/admin checks. Fields left as None are
    /// unchanged. Enabling `forward_query_params` additionally requires Pro+.
    pub async fn update_org_settings(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
        forward_query_params: Option<bool>,
        exclude_ambiguous_chars: Option<bool>,
    ) -> Result<OrgSettings, AppError> {
        let repo = OrgRepository::new();

        self.require_owner_or_admin(
            db,
            org_id,
            user_id,
            "Only org owners and admins can change organization settings",
        )
        .await?;

        if let Some(forward) = forward_query_params {
            let org = repo
                .get_by_id(db, org_id)
                .await?
                .ok_or_else(|| AppError::Internal("Organization not found".to_string()))?;

            let tier = self.get_org_tier(db, &org).await;
            let is_pro_or_above = matches!(tier, Tier::Pro | Tier::Business | Tier::Unlimited);

            if forward && !is_pro_or_above {
                return Err(AppError::Forbidden(
                    "Query parameter forwarding requires a Pro plan or above.".to_string(),
                ));
            }

            repo.set_forward_query_params(db, org_id, forward).await?;
        }

        if let Some(exclude) = exclude_ambiguous_chars {
            repo.set_exclude_ambiguous_chars(db, org_id, exclude)
                .await?;
        }

        Ok(OrgSettings {
            forward_query_params: repo.get_forward_query_params(db, org_id).await?,
            exclude_ambiguous_chars: repo.get_exclude_ambiguous_chars(db, org_id).await?,
        })
    }

    // ─── Org Logo ─────────────────────────────────────────────────────────────

    /// Check org logo upload permissions (owner/admin + Pro+).
    ///
    /// Returns Ok(()) if the caller may upload/delete a logo.
    pub async fn check_logo_permission(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        self.require_owner_or_admin(
            db,
            org_id,
            user_id,
            "Only org owners and admins can upload a logo",
        )
        .await?;

        let repo = OrgRepository::new();
        let org = repo
            .get_by_id(db, org_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Organization not found".to_string()))?;

        let tier = self.get_org_tier(db, &org).await;
        if !matches!(tier, Tier::Pro | Tier::Business | Tier::Unlimited) {
            return Err(AppError::Forbidden(
                "Custom org logo requires a Pro plan or above.".to_string(),
            ));
        }
        Ok(())
    }

    /// Check delete logo permission (owner/admin only, no tier check).
    pub async fn check_delete_logo_permission(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        self.require_owner_or_admin(
            db,
            org_id,
            user_id,
            "Only org owners and admins can delete the logo",
        )
        .await?;
        Ok(())
    }

    /// Update the stored logo URL in D1.
    pub async fn set_logo_url(
        &self,
        db: &D1Database,
        org_id: &str,
        logo_url: Option<&str>,
    ) -> Result<(), AppError> {
        OrgRepository::new()
            .set_logo_url(db, org_id, logo_url)
            .await
            .map_err(AppError::from)
    }

    // ─── Org CRUD ─────────────────────────────────────────────────────────────

    /// Create a new organization linked to the user's highest-tier billing account.
    ///
    /// Uses `get_owned_by_user` (not the `users.org_id` pivot) so that a user who
    /// received a BA transfer automatically gets new orgs placed under their best BA.
    pub async fn create_org_with_billing(
        &self,
        db: &D1Database,
        user_id: &str,
        name: &str,
    ) -> Result<Organization, AppError> {
        let billing_repo = BillingRepository::new();
        let billing_account = billing_repo
            .get_owned_by_user(db, user_id)
            .await?
            .ok_or_else(|| AppError::Internal("No billing account found".to_string()))?;

        let repo = OrgRepository::new();
        let org = repo
            .create_with_billing_account(db, name, user_id, &billing_account.id)
            .await?;
        repo.add_member(db, &org.id, user_id, "owner").await?;

        Ok(org)
    }

    /// Get org with membership verification.
    ///
    /// Returns the org + member record, or Err(NotFound/Forbidden) if user is not a member.
    pub async fn get_org_as_member(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
    ) -> Result<(Organization, OrgMember), AppError> {
        let repo = OrgRepository::new();
        let member = repo
            .get_member(db, org_id, user_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Organization not found".to_string()))?;
        let org = repo
            .get_by_id(db, org_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Organization not found".to_string()))?;
        Ok((org, member))
    }

    /// Delete an organization: handle links (delete or migrate to target org), then delete org.
    ///
    /// `action` must be `"delete"` or `"migrate"`. When migrating, `target_org_id` must be provided
    /// and the caller must be an owner of the target org.
    #[allow(clippy::too_many_arguments)]
    pub async fn delete_org(
        &self,
        db: &D1Database,
        kv: &KvStore,
        org_id: &str,
        user_id: &str,
        action: &str,
        target_org_id: Option<&str>,
    ) -> Result<(), AppError> {
        let repo = OrgRepository::new();
        let link_repo = LinkRepository::new();
        let billing_repo = BillingRepository::new();

        match action {
            "delete" => {
                let links = repo.get_links(db, org_id).await?;
                let domain_repo = CustomDomainRepository::new();
                let hostnames: Vec<String> = domain_repo
                    .get_by_org(db, org_id)
                    .await?
                    .into_iter()
                    .map(|domain| domain.hostname)
                    .collect();

                let mut first_error = None;
                for link in &links {
                    if let Err(error) = crate::kv::delete_link_mapping_everywhere_for_hostnames(
                        kv,
                        org_id,
                        &link.short_code,
                        &hostnames,
                    )
                    .await
                        && first_error.is_none()
                    {
                        first_error = Some(error.to_string());
                    }
                }
                if let Some(error) = first_error {
                    return Err(AppError::Internal(format!(
                        "Failed to remove organization link KV mappings: {error}"
                    )));
                }

                repo.delete_all_links(db, org_id).await?;
            }
            "migrate" => {
                let target_id = target_org_id.ok_or_else(|| {
                    AppError::BadRequest(
                        "target_org_id is required when action is migrate".to_string(),
                    )
                })?;

                let target_member = repo.get_member(db, target_id, user_id).await?;
                match &target_member {
                    Some(m) if m.role == "owner" => {}
                    Some(_) => {
                        return Err(AppError::Forbidden(
                            "You must be an owner of the target organization".to_string(),
                        ));
                    }
                    None => {
                        return Err(AppError::NotFound(
                            "Target organization not found".to_string(),
                        ));
                    }
                }

                let target_org = repo.get_by_id(db, target_id).await?.ok_or_else(|| {
                    AppError::NotFound("Target organization not found".to_string())
                })?;

                let target_billing_account_id =
                    target_org.billing_account_id.as_deref().ok_or_else(|| {
                        AppError::Internal("Target organization has no billing account".to_string())
                    })?;
                let target_billing_account = billing_repo
                    .get_by_id(db, target_billing_account_id)
                    .await?
                    .ok_or_else(|| AppError::NotFound("Billing account not found".to_string()))?;

                let target_tier =
                    Tier::from_str_value(&target_billing_account.tier).unwrap_or(Tier::Free);
                let target_limits = target_tier.limits();
                let source_link_count = repo.count_links(db, org_id).await?;

                if let Some(max_links) = target_limits.max_links_per_month {
                    let now = chrono::Utc::now();
                    let year_month = format!("{}-{:02}", now.year(), now.month());
                    let target_current_usage = billing_repo
                        .get_monthly_counter(db, target_billing_account_id, &year_month)
                        .await?;

                    let target_available = max_links - target_current_usage;
                    if source_link_count > target_available {
                        return Err(AppError::BadRequest(format!(
                            "Target billing account has insufficient capacity. Available slots: {target_available}, Required: {source_link_count}"
                        )));
                    }

                    billing_repo
                        .increment_monthly_counter(
                            db,
                            target_billing_account_id,
                            &year_month,
                            source_link_count,
                        )
                        .await?;
                }

                let source_links = repo.get_links(db, org_id).await?;
                let domain_repo = CustomDomainRepository::new();
                let source_hostnames: Vec<String> = domain_repo
                    .get_by_org(db, org_id)
                    .await?
                    .into_iter()
                    .map(|domain| domain.hostname)
                    .collect();

                repo.migrate_links(db, org_id, target_id).await?;

                let mut first_error = None;
                for source_link in &source_links {
                    let target_sync_result =
                        match link_repo.get_by_id_no_auth_all(db, &source_link.id).await {
                            Ok(Some(link)) if link.org_id == target_id => {
                                link_repo.sync_kv_from_link(db, kv, &link).await
                            }
                            Ok(Some(_) | None) => Err(worker::Error::RustError(
                                "Migrated link not found in target organization".to_string(),
                            )),
                            Err(error) => Err(error),
                        };
                    if let Err(error) = target_sync_result
                        && first_error.is_none()
                    {
                        first_error = Some(error.to_string());
                    }

                    if let Err(error) = crate::kv::sync_custom_domain_kv_for_hostnames(
                        kv,
                        &source_hostnames,
                        &source_link.short_code,
                        None,
                    )
                    .await
                        && first_error.is_none()
                    {
                        first_error = Some(error.to_string());
                    }
                }
                if let Some(error) = first_error {
                    return Err(AppError::Internal(format!(
                        "Failed to synchronize migrated link KV mappings: {error}"
                    )));
                }
            }
            _ => {
                return Err(AppError::BadRequest(
                    "Invalid action. Must be 'delete' or 'migrate'".to_string(),
                ));
            }
        }

        repo.delete(db, org_id).await?;
        Ok(())
    }

    // ─── Member Exclusions (JIT tombstones) ─────────────────────────────────────

    /// List members blocked from automatic re-joining (owner/admin only).
    pub async fn list_exclusions(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
    ) -> Result<Vec<crate::models::OrgMemberExclusion>, AppError> {
        self.require_owner_or_admin(
            db,
            org_id,
            user_id,
            "Only org owners and admins can view member exclusions",
        )
        .await?;
        Ok(OrgRepository::new().list_exclusions(db, org_id).await?)
    }

    /// Remove a member exclusion, restoring automatic JIT provisioning for
    /// that user on their next sign-in (owner/admin only).
    pub async fn remove_exclusion(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
        target_user_id: &str,
    ) -> Result<(), AppError> {
        self.require_owner_or_admin(
            db,
            org_id,
            user_id,
            "Only org owners and admins can manage member exclusions",
        )
        .await?;
        OrgRepository::new()
            .remove_exclusion(db, org_id, target_user_id)
            .await?;
        Ok(())
    }

    // ─── Organization Domains (JIT provisioning) ──────────────────────────────

    /// Ensure the caller may manage domains for this org: owner/admin role and
    /// a Business-or-above tier (domain-based provisioning is a Business feature).
    async fn require_domain_management(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        self.require_owner_or_admin(
            db,
            org_id,
            user_id,
            "Only org owners and admins can manage domains",
        )
        .await?;

        let repo = OrgRepository::new();
        let org = repo
            .get_by_id(db, org_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Organization not found".to_string()))?;

        let tier = self.get_org_tier(db, &org).await;
        if !matches!(tier, Tier::Business | Tier::Unlimited) {
            return Err(AppError::Forbidden(
                "Domain verification requires a Business plan or above.".to_string(),
            ));
        }
        Ok(())
    }

    /// List an org's domains (any member may view). Each domain is augmented with
    /// a best-effort `is_cloudflare` flag for unverified domains, computed
    /// server-side so the browser stays within its content-security policy.
    pub async fn list_domains(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
    ) -> Result<Vec<OrgDomainWithStatus>, AppError> {
        let org_repo = OrgRepository::new();
        let member = org_repo.get_member(db, org_id, user_id).await?;
        let Some(member) = member else {
            return Err(AppError::NotFound("Organization not found".to_string()));
        };
        // Verification tokens and the Cloudflare hint are only useful to
        // members who can act on them; plain members see status without the
        // secret, and cannot trigger external DNS lookups through this endpoint.
        let can_manage = matches!(member.role.as_str(), "owner" | "admin");

        let domains = OrgDomainRepository::new().list_by_org(db, org_id).await?;

        let mut out = Vec::with_capacity(domains.len());
        for mut domain in domains {
            // Only pending domains surface the "Open Cloudflare" shortcut, so
            // skip the extra DNS lookup for already-verified ones.
            let is_cloudflare = if can_manage && !domain.is_verified {
                crate::utils::dns::is_cloudflare_domain(&domain.domain).await
            } else {
                false
            };
            if !can_manage {
                domain.verification_token = None;
            }
            out.push(OrgDomainWithStatus {
                domain,
                is_cloudflare,
            });
        }
        Ok(out)
    }

    /// Add a domain verification challenge to an org. Returns the created
    /// challenge and the TXT record the admin must publish.
    pub async fn add_domain_challenge(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
        domain: &str,
    ) -> Result<(OrgDomain, String), AppError> {
        self.require_domain_management(db, org_id, user_id).await?;

        let domain =
            crate::utils::validation::validate_org_domain(domain).map_err(AppError::BadRequest)?;

        let domain_repo = OrgDomainRepository::new();
        if let Some(record) = domain_repo.get_by_domain(db, &domain).await?
            && record.is_verified
        {
            return Err(AppError::Conflict(
                "Domain is already verified by an organization".to_string(),
            ));
        }

        // Cap the number of domains per org — each pending domain can trigger
        // external DNS lookups on list, so unbounded growth is an availability risk.
        let existing = domain_repo.list_by_org(db, org_id).await?;
        if existing.len() >= MAX_ORG_DOMAINS_PER_ORG {
            return Err(AppError::BadRequest(format!(
                "Organization domain limit reached ({MAX_ORG_DOMAINS_PER_ORG})"
            )));
        }

        let token = uuid::Uuid::new_v4().to_string().replace('-', "");
        let org_domain = domain_repo
            .add_challenge(db, org_id, &domain, &token)
            .await?;
        let verification_record = format!("rushomon-verification={token}");
        Ok((org_domain, verification_record))
    }

    /// Verify DNS ownership of an org domain by checking its TXT record.
    pub async fn verify_domain(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
        domain: &str,
    ) -> Result<(), AppError> {
        self.require_domain_management(db, org_id, user_id).await?;

        let domain =
            crate::utils::validation::validate_org_domain(domain).map_err(AppError::BadRequest)?;

        let domain_repo = OrgDomainRepository::new();
        let record = domain_repo
            .get_by_domain(db, &domain)
            .await?
            .ok_or_else(|| {
                AppError::BadRequest(format!(
                    "DNS record for {domain} not found or incorrect. Please check your DNS settings and try again in a few minutes."
                ))
            })?;

        if record.org_id != org_id {
            return Err(AppError::Forbidden(
                "Domain does not belong to this organization".to_string(),
            ));
        }

        let token = record.verification_token.clone().ok_or_else(|| {
            AppError::BadRequest("No verification token found for this domain".to_string())
        })?;

        if !crate::utils::dns::verify_dns_txt(&domain, &token).await? {
            return Err(AppError::BadRequest(format!(
                "DNS record for {domain} not found or incorrect. Please check your DNS settings and try again in a few minutes."
            )));
        }

        // Verification is scoped atomically to this exact challenge row. If
        // another org verified the same domain first, the partial unique index
        // makes this update fail with a constraint violation.
        match domain_repo.mark_verified(db, &record.id, &token).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(AppError::Conflict(
                "Domain verification state changed — please try again".to_string(),
            )),
            Err(e) if e.to_string().contains("UNIQUE constraint failed") => Err(
                AppError::Conflict("Domain is already verified by an organization".to_string()),
            ),
            Err(e) => Err(AppError::Internal(e.to_string())),
        }
    }

    /// Remove a domain from an org.
    ///
    /// Unlike add/verify, deletion does not require a Business tier — an org
    /// that downgraded must always be able to disable domain provisioning.
    pub async fn delete_domain(
        &self,
        db: &D1Database,
        org_id: &str,
        user_id: &str,
        domain: &str,
    ) -> Result<(), AppError> {
        self.require_owner_or_admin(
            db,
            org_id,
            user_id,
            "Only org owners and admins can manage domains",
        )
        .await?;
        let domain =
            crate::utils::validation::validate_org_domain(domain).map_err(AppError::BadRequest)?;
        OrgDomainRepository::new()
            .delete(db, org_id, &domain)
            .await?;
        Ok(())
    }
}

/// An org domain augmented with a server-computed Cloudflare-nameserver hint.
#[derive(serde::Serialize)]
pub struct OrgDomainWithStatus {
    #[serde(flatten)]
    pub domain: OrgDomain,
    pub is_cloudflare: bool,
}
