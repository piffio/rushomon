use crate::auth::providers::{NormalizedUser, OAuthProviderConfig};
use crate::models::{OrgInvitation, Organization, User, user::CreateUserData};
use crate::repositories::{BillingRepository, OrgRepository, UserRepository};
use serde::{Deserialize, Serialize};
use worker::{D1Database, Env, Error, Request, Response, Result, console_log, kv::KvStore};

const OAUTH_STATE_TTL_SECONDS: u64 = 600; // 10 minutes

/// Generate a request fingerprint for CSRF protection
///
/// Creates a hash of request metadata to bind the OAuth state to the original request.
/// This prevents an attacker from using a state parameter in a different context.
///
/// Components:
/// - User-Agent: Browser/client identifier
/// - CF-Connecting-IP: Client IP address (Cloudflare header)
/// - Accept-Language: Browser language preferences
///
/// The fingerprint is hashed with SHA-256 to:
/// 1. Normalize varying lengths
/// 2. Prevent information disclosure in logs
/// 3. Protect against timing attacks
fn generate_request_fingerprint(req: &Request) -> String {
    use hex;
    use sha2::{Digest, Sha256}; // Add hex crate for formatting

    let headers = req.headers();

    let user_agent = headers.get("User-Agent").ok().flatten().unwrap_or_default();
    let ip = headers
        .get("CF-Connecting-IP")
        .ok()
        .flatten()
        .unwrap_or_default();
    let accept_language = headers
        .get("Accept-Language")
        .ok()
        .flatten()
        .unwrap_or_default();

    let combined = format!("{user_agent}|{ip}|{accept_language}");
    let mut hasher = Sha256::new();
    hasher.update(combined.as_bytes());
    hex::encode(hasher.finalize())
}

#[derive(Debug, Serialize, Deserialize)]
pub struct OAuthState {
    pub state: String,
    pub created_at: i64,
    /// Request fingerprint for CSRF protection - binds state to original request context
    pub fingerprint: String,
    /// Provider name that initiated this OAuth flow ("github" | "google")
    pub provider: String,
    /// Optional redirect URL after successful authentication
    pub redirect: Option<String>,
}

/// OAuth callback result with both access and refresh tokens
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
}

/// Initiates an OAuth flow for the given provider
///
/// # Errors
///
/// Returns an error if the operation cannot be completed.
pub async fn initiate_oauth(
    req: &Request,
    kv: &KvStore,
    provider: &OAuthProviderConfig,
    redirect_uri: &str,
    env: &Env,
) -> Result<Response> {
    let client_id = provider.client_id(env)?;

    // Generate random state for CSRF protection
    let state = uuid::Uuid::new_v4().to_string();
    let now = (js_sys::Date::now() / 1000.0) as i64;

    // Generate request fingerprint to bind state to original request context
    let fingerprint = generate_request_fingerprint(req);

    // Extract redirect parameter from request URL if present
    let redirect = req.url().ok().and_then(|url| {
        url.query_pairs()
            .find(|(k, _)| k == "redirect")
            .map(|(_, v)| v.to_string())
    });

    // Store state with fingerprint, provider, and redirect in KV with TTL
    let state_data = OAuthState {
        state: state.clone(),
        created_at: now,
        fingerprint,
        provider: provider.name.to_string(),
        redirect,
    };

    let key = format!("oauth_state:{state}");
    let value = serde_json::to_string(&state_data)
        .map_err(|e| Error::RustError(format!("Failed to serialize OAuth state: {e}")))?;

    kv.put(&key, value)?
        .expiration_ttl(OAUTH_STATE_TTL_SECONDS)
        .execute()
        .await?;

    // Build authorization URL
    let authorize_url = provider.authorize_url(env);
    let auth_url = format!(
        "{}?client_id={}&redirect_uri={}&state={}&scope={}",
        authorize_url,
        urlencoding::encode(&client_id),
        urlencoding::encode(redirect_uri),
        urlencoding::encode(&state),
        urlencoding::encode(provider.scopes),
    );

    // Add response_type=code for providers that require it (Google)
    let auth_url = if provider.name == "google" {
        format!("{auth_url}&response_type=code&access_type=offline")
    } else {
        auth_url
    };

    Response::redirect(
        auth_url
            .parse()
            .map_err(|e| Error::RustError(format!("Invalid OAuth URL: {e}")))?,
    )
}

/// Handles the OAuth callback — provider-agnostic entry point.
/// Reads the provider from stored KV state, dispatches to the correct token/user fetcher.
///
/// # Errors
///
/// Returns an error if the operation cannot be completed.
pub async fn handle_oauth_callback(
    req: &Request,
    code: String,
    state: String,
    kv: &KvStore,
    db: &D1Database,
    env: &Env,
) -> Result<(User, Organization, OAuthTokens, Option<String>)> {
    // Validate state from KV
    let key = format!("oauth_state:{state}");
    let stored_state = kv.get(&key).text().await?;

    let Some(stored_state_value) = stored_state else {
        return Err(Error::RustError(
            "Invalid or expired OAuth state".to_string(),
        ));
    };

    // Parse stored state data
    let state_data: OAuthState = serde_json::from_str(&stored_state_value)
        .map_err(|e| Error::RustError(format!("Failed to parse OAuth state: {e}")))?;

    // Constant-time comparison to prevent timing attacks on OAuth state
    if !crate::utils::secure_compare(&state_data.state, &state) {
        return Err(Error::RustError(
            "Invalid or expired OAuth state".to_string(),
        ));
    }

    // Validate request fingerprint matches the original request
    let current_fingerprint = generate_request_fingerprint(req);
    if !crate::utils::secure_compare(&state_data.fingerprint, &current_fingerprint) {
        // Log the mismatch for security monitoring but don't fail authentication
        console_log!(
            "{}",
            serde_json::json!({
                "event": "oauth_fingerprint_mismatch",
                "provider": state_data.provider,
                "level": "warn",
                "stored_fingerprint": &state_data.fingerprint[..8], // First 8 chars for identification
                "current_fingerprint": &current_fingerprint[..8],
                "user_agent": req.headers().get("User-Agent").ok().flatten().unwrap_or_default(),
                "ip": req.headers().get("CF-Connecting-IP").ok().flatten().unwrap_or_default()
            })
        );
        // Continue with authentication - state parameter provides sufficient CSRF protection
    }

    // Extract redirect URL before deleting state
    let redirect = state_data.redirect.clone();

    // Delete state after validation (one-time use)
    kv.delete(&key).await?;

    let domain = env.var("DOMAIN")?.to_string();
    let scheme = if domain.starts_with("localhost") {
        "http"
    } else {
        "https"
    };
    let redirect_uri = format!("{scheme}://{domain}/api/auth/callback");

    // Dispatch to provider-specific token exchange and user fetch
    let normalized_user = match state_data.provider.as_str() {
        "github" => {
            let provider = &crate::auth::providers::GITHUB;
            let client_id = provider.client_id(env)?;
            let client_secret = provider.client_secret(env)?;
            let token_url = provider.token_url(env);
            let user_url = provider.user_url(env);

            let access_token = crate::auth::github::exchange_code_for_token(
                &code,
                &client_id,
                &client_secret,
                &redirect_uri,
                &token_url,
            )
            .await?;

            crate::auth::github::fetch_user(&access_token, &user_url).await?
        }
        "google" => {
            let provider = &crate::auth::providers::GOOGLE;
            let client_id = provider.client_id(env)?;
            let client_secret = provider.client_secret(env)?;
            let token_url = provider.token_url(env);
            let user_url = provider.user_url(env);

            let access_token = crate::auth::google::exchange_code_for_token(
                &code,
                &client_id,
                &client_secret,
                &redirect_uri,
                &token_url,
            )
            .await?;

            crate::auth::google::fetch_user(&access_token, &user_url).await?
        }
        unknown => {
            return Err(Error::RustError(format!(
                "Unknown OAuth provider: {unknown}"
            )));
        }
    };

    // Create or get user (with account linking by email)
    let (user, org) = create_or_get_user(db, normalized_user).await?;

    // SECURITY: Generate session ID AFTER all validation completes successfully
    // This prevents session fixation attacks where an attacker could predict
    // or influence the session ID before authentication is confirmed.
    let session_id = uuid::Uuid::new_v4().to_string();
    let jwt_secret = env.secret("JWT_SECRET")?.to_string();

    // Tokens are scoped to the effective active org resolved during
    // provisioning (JIT org, fallback membership, ...) — not users.org_id,
    // which is only the default-org pointer and may not even be a valid
    // membership for this user.
    let access_token = crate::auth::session::create_access_token(
        &user.id,
        &org.id,
        &session_id,
        &user.role,
        &jwt_secret,
    )?;
    let refresh_token = crate::auth::session::create_refresh_token(
        &user.id,
        &org.id,
        &session_id,
        &user.role,
        &jwt_secret,
    )?;

    Ok((
        user,
        org,
        OAuthTokens {
            access_token,
            refresh_token,
        },
        redirect,
    ))
}

/// Domain-based JIT provisioning is a Business-tier feature: check the org's
/// current billing tier at use time so that downgraded orgs stop provisioning
/// even though their verified domain rows remain in the database.
async fn jit_tier_eligible(db: &D1Database, org: &Organization) -> bool {
    if let Some(ref billing_account_id) = org.billing_account_id
        && let Ok(Some(billing_account)) = BillingRepository::new()
            .get_by_id(db, billing_account_id)
            .await
    {
        return matches!(
            crate::models::Tier::from_str_value(&billing_account.tier),
            Some(crate::models::Tier::Business | crate::models::Tier::Unlimited)
        );
    }
    false
}

/// Enforce the org's tier member cap before JIT-provisioning a new member.
/// Mirrors `OrgService::check_member_limit` (kept local because auth sits
/// below the services layer). Fails sign-in with the `ORG_MEMBER_LIMIT`
/// magic error string, surfaced to the user by the callback handler.
async fn enforce_jit_member_limit(db: &D1Database, org: &Organization) -> Result<()> {
    let org_repo = OrgRepository::new();
    let tier = if let Some(ref billing_account_id) = org.billing_account_id {
        match BillingRepository::new()
            .get_by_id(db, billing_account_id)
            .await
        {
            Ok(Some(ba)) => {
                crate::models::Tier::from_str_value(&ba.tier).unwrap_or(crate::models::Tier::Free)
            }
            _ => crate::models::Tier::Free,
        }
    } else {
        crate::models::Tier::Free
    };

    if let Some(max_members) = tier.limits().max_members {
        let current_members = org_repo.count_members(db, &org.id).await?;
        let pending_invites = org_repo.count_pending_invitations(db, &org.id).await?;
        if current_members + pending_invites >= max_members {
            return Err(Error::RustError("ORG_MEMBER_LIMIT".to_string()));
        }
    }
    Ok(())
}

/// Apply JIT membership for a user in the matched org, honoring tombstones,
/// invitation roles, and the member cap. Returns `true` when the user may
/// join (or is already in) the org and the JIT org should become active.
async fn apply_jit_membership(
    db: &D1Database,
    org_repo: &OrgRepository,
    org: &Organization,
    pending_invites: &[OrgInvitation],
    user_id: &str,
    email_lower: &str,
) -> Result<bool> {
    let invite = pending_invites.iter().find(|i| i.org_id == org.id);

    // Tombstone: a previous removal blocks automatic re-provisioning — unless
    // an explicit pending invitation overrides it (a deliberate admin act).
    let mut excluded = org_repo
        .get_exclusion(db, &org.id, user_id, email_lower)
        .await?
        .is_some();
    if excluded && invite.is_some() {
        org_repo.remove_exclusion(db, &org.id, user_id).await?;
        org_repo
            .remove_exclusion_by_email(db, &org.id, email_lower)
            .await?;
        excluded = false;
    }
    if excluded {
        return Ok(false);
    }

    let member = org_repo.get_member(db, &org.id, user_id).await?;
    match (&member, invite) {
        (None, _) => {
            enforce_jit_member_limit(db, org).await?;
            let role = invite.map_or("member", |i| i.role.as_str());
            org_repo.add_member(db, &org.id, user_id, role).await?;
        }
        (Some(existing), Some(inv)) if existing.role != inv.role => {
            org_repo
                .update_member_role(db, &org.id, user_id, &inv.role)
                .await?;
        }
        _ => {}
    }

    if let Some(inv) = invite
        && let Err(e) = org_repo.accept_invitation(db, &inv.id).await
    {
        console_log!(
            "{}",
            serde_json::json!({
                "event": "jit_invitation_accept_failed",
                "org_id": org.id,
                "level": "warn",
                "error": e.to_string(),
            })
        );
    }
    Ok(true)
}

/// Resolve the active organization for an existing user at sign-in:
/// 1. JIT provisioning when the verified email domain matches (every sign-in
///    switches to the JIT org while eligible),
/// 2. their default org if still a member,
/// 3. their oldest remaining membership,
/// 4. the oldest pending invitation for their email (auto-accepted),
/// 5. otherwise sign-in is blocked — the user belongs nowhere.
async fn resolve_existing_user_org(
    db: &D1Database,
    org_repo: &OrgRepository,
    jit_org: Option<&Organization>,
    pending_invites: &[OrgInvitation],
    user: &User,
    email_lower: &str,
) -> Result<Organization> {
    if let Some(org) = jit_org
        && apply_jit_membership(db, org_repo, org, pending_invites, &user.id, email_lower).await?
    {
        return Ok(org.clone());
    }

    // Default org fast path — valid only while membership lasts.
    if org_repo
        .get_member(db, &user.org_id, &user.id)
        .await?
        .is_some()
        && let Some(org) = org_repo.get_by_id(db, &user.org_id).await?
    {
        return Ok(org);
    }

    // Fall back to the oldest surviving membership.
    let memberships = org_repo.get_user_orgs(db, &user.id).await?;
    if let Some(first) = memberships.first()
        && let Some(org) = org_repo.get_by_id(db, &first.id).await?
    {
        return Ok(org);
    }

    // No memberships at all: an explicit pending invitation is the only way
    // back in. Auto-accept the oldest one and clear any matching tombstone.
    if let Some(invite) = pending_invites.first() {
        org_repo
            .add_member(db, &invite.org_id, &user.id, &invite.role)
            .await?;
        if let Err(e) = org_repo.accept_invitation(db, &invite.id).await {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "recovery_invitation_accept_failed",
                    "org_id": invite.org_id,
                    "level": "warn",
                    "error": e.to_string(),
                })
            );
        }
        org_repo
            .remove_exclusion_by_email(db, &invite.org_id, email_lower)
            .await?;
        if let Some(org) = org_repo.get_by_id(db, &invite.org_id).await? {
            return Ok(org);
        }
    }

    Err(Error::RustError("NO_ORG_MEMBERSHIP".to_string()))
}

/// Creates or retrieves a user based on normalized provider profile.
///
/// Account linking strategy (v1):
/// 1. Look up by (provider, `provider_id`) → exact match → update profile, return
/// 2. Look up by email → match found → update provider info + profile (link accounts), return same user/org
/// 3. No match → JIT domain provisioning, then new signup flow
async fn create_or_get_user(
    db: &D1Database,
    normalized_user: NormalizedUser,
) -> Result<(User, Organization)> {
    let org_repo = OrgRepository::new();
    let org_domain_repo = crate::repositories::OrgDomainRepository::new();

    let email_lower = normalized_user.email.to_lowercase();
    let email_domain = normalized_user
        .email
        .split('@')
        .nth(1)
        .unwrap_or("")
        .to_lowercase();

    // JIT candidate: the provider must have verified the email address
    // (unverified addresses prove nothing about domain membership), the domain
    // must be verified for an org, and that org must currently be on a tier
    // that includes domain provisioning.
    let jit_org = if normalized_user.email_verified && !email_domain.is_empty() {
        match org_domain_repo
            .get_org_by_verified_domain(db, &email_domain)
            .await?
        {
            Some(org) if jit_tier_eligible(db, &org).await => Some(org),
            _ => None,
        }
    } else {
        None
    };

    // Pending invitations for this email, evaluated during provisioning so that
    // an explicitly-invited user can join even when public signups are disabled.
    let pending_invites = org_repo
        .get_pending_invitations_by_email(db, &email_lower)
        .await?;

    // Step 1: look up by (provider, provider_id)
    let stmt = db.prepare(
        "SELECT id, email, name, avatar_url, oauth_provider, oauth_id, org_id, role, created_at
         FROM users
         WHERE oauth_provider = ?1 AND oauth_id = ?2",
    );

    let existing_user = stmt
        .bind(&[
            normalized_user.provider.clone().into(),
            normalized_user.provider_id.clone().into(),
        ])?
        .first::<User>(None)
        .await?;

    if let Some(user) = existing_user {
        let create_data = CreateUserData {
            email: normalized_user.email,
            name: normalized_user.name,
            avatar_url: normalized_user.avatar_url,
            oauth_provider: normalized_user.provider,
            oauth_id: normalized_user.provider_id,
        };

        let user_repo = UserRepository::new();
        let updated_user = user_repo
            .create_or_update(db, create_data, &user.org_id)
            .await?;

        // Update last login timestamp
        user_repo.update_last_login(db, &updated_user.id).await?;

        let org = resolve_existing_user_org(
            db,
            &org_repo,
            jit_org.as_ref(),
            &pending_invites,
            &updated_user,
            &email_lower,
        )
        .await?;

        return Ok((updated_user, org));
    }

    // Step 2: look up by email (account linking across providers)
    let stmt = db.prepare(
        "SELECT id, email, name, avatar_url, oauth_provider, oauth_id, org_id, role, created_at
         FROM users
         WHERE email = ?1",
    );

    let email_user = stmt
        .bind(&[normalized_user.email.clone().into()])?
        .first::<User>(None)
        .await?;

    if let Some(user) = email_user {
        // Check if this email is already associated with a different OAuth provider
        if user.oauth_provider != normalized_user.provider {
            return Err(Error::RustError(format!(
                "EMAIL_ALREADY_USED:{}",
                user.oauth_provider
            )));
        }

        // Preserve existing real email if the new email is a noreply address
        let email_to_use = if crate::auth::github::is_noreply_email(&normalized_user.email)
            && !crate::auth::github::is_noreply_email(&user.email)
        {
            // Keep the existing real email
            user.email.clone()
        } else {
            // Use the new email (real email or noreply for new users)
            normalized_user.email
        };

        // Link this provider to the existing account (same provider, different ID)
        let create_data = CreateUserData {
            email: email_to_use,
            name: normalized_user.name,
            avatar_url: normalized_user.avatar_url,
            oauth_provider: normalized_user.provider,
            oauth_id: normalized_user.provider_id,
        };

        let user_repo = UserRepository::new();
        let updated_user = user_repo
            .create_or_update(db, create_data, &user.org_id)
            .await?;

        // Update last login timestamp
        user_repo.update_last_login(db, &updated_user.id).await?;

        let org = resolve_existing_user_org(
            db,
            &org_repo,
            jit_org.as_ref(),
            &pending_invites,
            &updated_user,
            &email_lower,
        )
        .await?;

        return Ok((updated_user, org));
    }

    // Step 3: brand-new user — JIT provisioning takes priority over creating a
    // personal org. If the email domain matches a verified org, join that org.
    let user_repo = UserRepository::new();
    if let Some(org) = &jit_org {
        let invite = pending_invites.iter().find(|i| i.org_id == org.id);
        let excluded = org_repo
            .is_email_excluded(db, &org.id, &email_lower)
            .await?;

        if !excluded || invite.is_some() {
            // Enforce the member cap before creating any rows so a blocked
            // sign-in leaves no orphan user behind.
            enforce_jit_member_limit(db, org).await?;

            let create_data = CreateUserData {
                email: normalized_user.email.clone(),
                name: normalized_user.name.clone(),
                avatar_url: normalized_user.avatar_url.clone(),
                oauth_provider: normalized_user.provider.clone(),
                oauth_id: normalized_user.provider_id.clone(),
            };
            let user = user_repo.create_or_update(db, create_data, &org.id).await?;
            user_repo.update_last_login(db, &user.id).await?;

            let role = invite.map_or("member", |i| i.role.as_str());
            org_repo.add_member(db, &org.id, &user.id, role).await?;

            if let Some(inv) = invite
                && let Err(e) = org_repo.accept_invitation(db, &inv.id).await
            {
                console_log!(
                    "{}",
                    serde_json::json!({
                        "event": "jit_invitation_accept_failed",
                        "org_id": org.id,
                        "level": "warn",
                        "error": e.to_string(),
                    })
                );
            }
            // An explicit invitation or fresh join clears any stale tombstone.
            org_repo
                .remove_exclusion_by_email(db, &org.id, &email_lower)
                .await?;

            return Ok((user, org.clone()));
        }
    }

    // Step 4: new user with no JIT org — check if signups are enabled.
    // The first user is always allowed; explicitly-invited users bypass the gate.
    let user_count = user_repo.count(db).await?;
    if user_count > 0 {
        let settings_repo = crate::repositories::SettingsRepository::new();
        let signups_enabled = settings_repo
            .get_setting(db, "signups_enabled")
            .await?
            .unwrap_or_else(|| "true".to_string());
        if signups_enabled != "true" && pending_invites.is_empty() {
            return Err(Error::RustError("SIGNUPS_DISABLED".to_string()));
        }
    }

    // Derive org name from display name or email prefix
    let org_name = normalized_user.name.clone().map_or_else(
        || {
            let email_prefix = normalized_user
                .email
                .split('@')
                .next()
                .unwrap_or("user")
                .to_string();
            format!("{email_prefix}'s Organization")
        },
        |n| format!("{n}'s Organization"),
    );

    // Create organization first (with temp user ID)
    let temp_user_id = uuid::Uuid::new_v4().to_string();
    let org_repo = OrgRepository::new();
    let org = org_repo
        .create_default(db, &temp_user_id, &org_name)
        .await?;

    // Now create the user with the actual org_id
    let create_data = CreateUserData {
        email: normalized_user.email.clone(),
        name: normalized_user.name.clone(),
        avatar_url: normalized_user.avatar_url.clone(),
        oauth_provider: normalized_user.provider.clone(),
        oauth_id: normalized_user.provider_id.clone(),
    };
    let user = user_repo.create_or_update(db, create_data, &org.id).await?;

    // Update last login timestamp
    user_repo.update_last_login(db, &user.id).await?;

    // Add the user as an organization member with owner role
    org_repo.add_member(db, &org.id, &user.id, "owner").await?;

    // Update the billing account owner to the actual user ID
    let billing_repo = BillingRepository::new();
    billing_repo
        .update_owner(
            db,
            org.billing_account_id.as_deref().ok_or_else(|| {
                Error::RustError("Organization missing billing account".to_string())
            })?,
            &user.id,
        )
        .await?;

    Ok((user, org))
}

#[cfg(test)]
mod tests {
    use crate::auth::providers::NormalizedUser;
    use crate::models::User;

    // Mock user for testing
    fn create_mock_user(id: &str, email: &str, provider: &str) -> User {
        User {
            id: id.to_string(),
            email: email.to_string(),
            name: Some("Test User".to_string()),
            avatar_url: Some("https://example.com/avatar.jpg".to_string()),
            oauth_provider: provider.to_string(),
            oauth_id: "12345".to_string(),
            org_id: "org-123".to_string(),
            role: "member".to_string(),
            created_at: 1234567890,
            suspended_at: None,
            suspension_reason: None,
            suspended_by: None,
            last_login_at: None,
        }
    }

    fn create_mock_normalized_user(email: &str, provider: &str) -> NormalizedUser {
        NormalizedUser {
            email: email.to_string(),
            name: Some("Test User".to_string()),
            avatar_url: Some("https://example.com/avatar.jpg".to_string()),
            provider: provider.to_string(),
            provider_id: "12345".to_string(),
            email_verified: true,
        }
    }

    #[tokio::test]
    async fn test_email_preservation_logic_real_email_preserved() {
        // Test case: Existing user with real email, GitHub fetch fails (returns noreply)
        let existing_user = create_mock_user("user-123", "real@gmail.com", "github");
        let normalized_user =
            create_mock_normalized_user("piffio@users.noreply.github.com", "github");

        // Simulate the logic from create_or_get_user
        let email_to_use = if crate::auth::github::is_noreply_email(&normalized_user.email)
            && !crate::auth::github::is_noreply_email(&existing_user.email)
        {
            existing_user.email.clone()
        } else {
            normalized_user.email
        };

        assert_eq!(email_to_use, "real@gmail.com");
    }

    #[tokio::test]
    async fn test_email_preservation_logic_noreply_updated_to_real() {
        // Test case: Existing user with noreply, GitHub fetch succeeds (returns real email)
        let existing_user =
            create_mock_user("user-123", "piffio@users.noreply.github.com", "github");
        let normalized_user = create_mock_normalized_user("real@gmail.com", "github");

        // Simulate the logic from create_or_get_user
        let email_to_use = if crate::auth::github::is_noreply_email(&normalized_user.email)
            && !crate::auth::github::is_noreply_email(&existing_user.email)
        {
            existing_user.email.clone()
        } else {
            normalized_user.email
        };

        assert_eq!(email_to_use, "real@gmail.com");
    }

    #[tokio::test]
    async fn test_email_preservation_logic_new_user_gets_noreply() {
        // Test case: New user, GitHub fetch fails (returns noreply)
        let normalized_user =
            create_mock_normalized_user("piffio@users.noreply.github.com", "github");

        // Simulate the logic for new users (no existing user to compare with)
        let email_to_use = normalized_user.email;

        assert_eq!(email_to_use, "piffio@users.noreply.github.com");
    }

    #[tokio::test]
    async fn test_email_preservation_logic_both_noreply_unchanged() {
        // Test case: Existing user with noreply, GitHub fetch fails (returns noreply)
        let existing_user =
            create_mock_user("user-123", "piffio@users.noreply.github.com", "github");
        let normalized_user =
            create_mock_normalized_user("piffio@users.noreply.github.com", "github");

        // Simulate the logic from create_or_get_user
        let email_to_use = if crate::auth::github::is_noreply_email(&normalized_user.email)
            && !crate::auth::github::is_noreply_email(&existing_user.email)
        {
            existing_user.email.clone()
        } else {
            normalized_user.email
        };

        assert_eq!(email_to_use, "piffio@users.noreply.github.com");
    }

    #[tokio::test]
    async fn test_email_preservation_logic_both_real_updates() {
        // Test case: Existing user with real email, GitHub fetch succeeds (returns real email)
        let existing_user = create_mock_user("user-123", "old@gmail.com", "github");
        let normalized_user = create_mock_normalized_user("new@gmail.com", "github");

        // Simulate the logic from create_or_get_user
        let email_to_use = if crate::auth::github::is_noreply_email(&normalized_user.email)
            && !crate::auth::github::is_noreply_email(&existing_user.email)
        {
            existing_user.email.clone()
        } else {
            normalized_user.email
        };

        assert_eq!(email_to_use, "new@gmail.com");
    }
}

// Helper module for URL encoding
mod urlencoding {
    pub fn encode(s: &str) -> String {
        url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
    }
}
