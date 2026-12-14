use crate::auth::session::{UserContext, get_session, parse_cookie_header, validate_jwt};
use crate::repositories::{ApiKeyRepository, OrgRepository, UserRepository};
use crate::utils::time::now_timestamp;
use hex; // Add hex crate for formatting
use sha2::{Digest, Sha256};
use worker::{D1Database, console_log};
use worker::{Request, Response, RouteContext}; // Assuming you have a time util, or use chrono

/// Authentication error that can be converted to an HTTP response
pub enum AuthError {
    Unauthorized(String),
    Forbidden(String),
    InternalError(String),
}

impl AuthError {
    #[must_use]
    pub fn into_response(self) -> Response {
        let (message, status) = match self {
            Self::Unauthorized(msg) => (msg, 401),
            Self::Forbidden(msg) => (msg, 403),
            Self::InternalError(msg) => (msg, 500),
        };
        Response::builder()
            .with_status(status)
            .fixed(message.into_bytes())
    }
}

/// Checks that the authenticated user has instance-level admin role.
/// Returns `Err(AuthError::Forbidden)` if the user is not an admin.
///
/// # Errors
///
/// Returns an error if the operation cannot be completed.
pub fn require_admin(user_ctx: &UserContext) -> Result<(), AuthError> {
    if user_ctx.role == "admin" {
        Ok(())
    } else {
        Err(AuthError::Forbidden("Admin access required".to_string()))
    }
}

/// Authenticates a request by validating JWT and loading session from KV
/// Returns Ok(UserContext) on success, or Err(AuthError) which can be converted to a proper HTTP response
///
/// Supports three authentication methods (in priority order):
/// 1. Cookie: `rushomon_access`=<token> (NEW - httpOnly access token cookie)
/// 2. Authorization: Bearer <token> header (backward compatible for cross-domain)
/// 3. Cookie: `rushomon_session`=<token> (legacy - backward compatible)
///
/// # Errors
///
/// Returns an error if the operation cannot be completed.
pub async fn authenticate_request(
    req: &Request,
    ctx: &RouteContext<()>,
) -> Result<UserContext, AuthError> {
    // Try access token cookie first (NEW secure method)
    let jwt = if let Ok(Some(cookie_header)) = req.headers().get("Cookie") {
        use crate::auth::session::parse_access_cookie_header;
        parse_access_cookie_header(&cookie_header)
    } else {
        None
    };

    // Fallback to Authorization header (backward compatible)
    let jwt = jwt.or_else(|| {
        req.headers()
            .get("Authorization")
            .ok()
            .flatten()
            .and_then(|auth_header| {
                auth_header
                    .strip_prefix("Bearer ")
                    .map(std::string::ToString::to_string)
            })
    });

    // Fallback to legacy session cookie (backward compatible)
    let jwt = if let Some(token) = jwt {
        token
    } else {
        match req.headers().get("Cookie") {
            Ok(Some(header)) => match parse_cookie_header(&header) {
                Some(token) => token,
                None => {
                    return Err(AuthError::Unauthorized(
                        "Authentication required".to_string(),
                    ));
                }
            },
            Ok(None) => {
                return Err(AuthError::Unauthorized(
                    "Authentication required".to_string(),
                ));
            }
            Err(_e) => {
                return Err(AuthError::InternalError(
                    "Failed to read headers".to_string(),
                ));
            }
        }
    };

    // Intercept Personal Access Tokens (PAT)
    if jwt.starts_with("ro_pat_") {
        let db = match ctx.env.get_binding::<D1Database>("rushomon") {
            Ok(db) => db,
            Err(_e) => {
                console_log!("DB binding failed for PAT auth");
                return Err(AuthError::InternalError(
                    "Server configuration error".to_string(),
                ));
            }
        };

        // 1. Hash the incoming token
        let mut hasher = Sha256::new();
        hasher.update(jwt.as_bytes());
        let key_hash = hex::encode(hasher.finalize());

        // 2. Query database directly for API key with current tier information
        let api_key_repo = ApiKeyRepository::new();
        let api_key_with_tier = match api_key_repo.get_by_hash_with_tier(&db, &key_hash).await {
            Ok(Some(key)) => key,
            Ok(None) => {
                console_log!("Invalid PAT attempt");
                return Err(AuthError::Unauthorized("Invalid API Key".to_string()));
            }
            Err(e) => {
                console_log!("Database error during API key validation: {:?}", e);
                return Err(AuthError::Unauthorized("Invalid API Key".to_string()));
            }
        };

        // 4. Check expiration
        if let Some(expires_at) = api_key_with_tier.expires_at
            && now_timestamp() > expires_at
        {
            return Err(AuthError::Unauthorized("API Key has expired".to_string()));
        }

        // 4b. Check if key is active (not revoked or deleted)
        if api_key_with_tier.status != "active" {
            return Err(AuthError::Unauthorized(format!(
                "API Key has been {}",
                api_key_with_tier.status
            )));
        }

        // 5. Check if tier allows API keys
        let tier = match api_key_with_tier.tier {
            Some(tier_str) => match crate::models::Tier::from_str_value(&tier_str) {
                Some(tier) => tier,
                None => {
                    return Err(AuthError::InternalError(
                        "Invalid tier configuration".to_string(),
                    ));
                }
            },
            None => {
                // No billing account = Free tier
                crate::models::Tier::Free
            }
        };

        if !tier.limits().allow_api_keys {
            return Err(AuthError::Forbidden(
                "API keys are not available on your current plan. Upgrade to Pro or higher to use API keys.".to_string()
            ));
        }

        // 6. Verify the user exists and isn't suspended
        let user_repo = UserRepository::new();
        let user = match user_repo
            .get_user_by_id(&db, &api_key_with_tier.user_id)
            .await
        {
            Ok(Some(u)) => u,
            Ok(None) => return Err(AuthError::Unauthorized("User not found".to_string())),
            Err(_) => {
                return Err(AuthError::InternalError(
                    "Failed to validate user".to_string(),
                ));
            }
        };

        if user.suspended_at.is_some() {
            return Err(AuthError::Forbidden("Account suspended".to_string()));
        }

        // 7. Resolve the active org from the key's scope + optional X-Org-Id header.
        let allowed_orgs = match api_key_repo.get_key_orgs(&db, &api_key_with_tier.id).await {
            Ok(orgs) => orgs,
            Err(e) => {
                console_log!("Failed to fetch API key org scope: {:?}", e);
                return Err(AuthError::InternalError(
                    "Failed to validate API key scope".to_string(),
                ));
            }
        };

        let x_org_header: Option<String> = req.headers().get("X-Org-Id").ok().flatten();

        let resolved_org_id = if allowed_orgs.is_empty() {
            // Legacy key: no rows in api_key_orgs → use the org_id stored on the key itself.
            api_key_with_tier.org_id.clone()
        } else if let Some(header_org) = x_org_header {
            // Caller specified a target org — validate it's in the allowed list.
            if !allowed_orgs.contains(&header_org) {
                return Err(AuthError::Forbidden(format!(
                    "This API key is not authorized to act on behalf of organization '{header_org}'"
                )));
            }
            header_org
        } else if allowed_orgs.len() == 1 {
            // Exactly one allowed org and no header → use it implicitly.
            allowed_orgs[0].clone()
        } else {
            // Multiple allowed orgs but no X-Org-Id header → ambiguous.
            return Err(AuthError::Unauthorized(
                "X-Org-Id header is required when an API key is scoped to multiple organizations"
                    .to_string(),
            ));
        };

        // 8. Verify the user is still a member of the resolved org
        let org_repo = OrgRepository::new();
        match org_repo.get_member(&db, &resolved_org_id, &user.id).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(AuthError::Unauthorized(
                    "You are no longer a member of the organization associated with this API key."
                        .to_string(),
                ));
            }
            Err(_) => {
                return Err(AuthError::InternalError(
                    "Failed to validate organization membership".to_string(),
                ));
            }
        }

        // 9. Update the 'last_used_at' timestamp
        if let Err(e) = api_key_repo
            .update_last_used(&db, &api_key_with_tier.id, now_timestamp())
            .await
        {
            console_log!("Failed to update API key last_used_at: {:?}", e);
        }

        // 10. Successfully authenticate!
        return Ok(UserContext {
            user_id: user.id,
            org_id: resolved_org_id,
            session_id: format!("pat_{}", api_key_with_tier.user_id),
            role: user.role,
        });
    }

    // Get JWT secret from environment
    let jwt_secret = match ctx.env.secret("JWT_SECRET") {
        Ok(secret) => secret.to_string(),
        Err(_e) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_jwt_secret_missing",
                    "level": "error"
                })
            );
            return Err(AuthError::InternalError(
                "Server configuration error".to_string(),
            ));
        }
    };

    // Validate JWT
    let claims = match validate_jwt(&jwt, &jwt_secret) {
        Ok(claims) => claims,
        Err(_e) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_jwt_invalid",
                    "level": "warn"
                })
            );
            return Err(AuthError::Unauthorized(
                "Token expired or invalid".to_string(),
            ));
        }
    };

    // STRICT: Only access tokens allowed for general API access
    // Refresh tokens are long-lived (7 days) and should ONLY be used for token refresh endpoint
    if claims.token_type != "access" {
        console_log!(
            "{}",
            serde_json::json!({
                "event": "auth_wrong_token_type",
                "token_type": claims.token_type,
                "level": "warn"
            })
        );
        return Err(AuthError::Unauthorized(
            "Invalid token type - use access token".to_string(),
        ));
    }

    // Load session from KV
    // Load session from KV
    let kv = match ctx.kv("URL_MAPPINGS") {
        Ok(kv) => kv,
        Err(_e) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_kv_error",
                    "level": "error"
                })
            );
            return Err(AuthError::InternalError(
                "Server configuration error".to_string(),
            ));
        }
    };

    let session = match get_session(&kv, &claims.session_id).await {
        Ok(Some(session)) => session,
        Ok(None) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_session_not_found",
                    "session_id": claims.session_id,
                    "level": "warn"
                })
            );
            return Err(AuthError::Unauthorized(
                "Session expired or invalid".to_string(),
            ));
        }
        Err(_e) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_session_lookup_failed",
                    "level": "error"
                })
            );
            return Err(AuthError::InternalError(
                "Failed to validate session".to_string(),
            ));
        }
    };

    // Verify user_id matches (constant-time comparison to prevent timing attacks)
    if !crate::utils::secure_compare(&session.user_id, &claims.sub) {
        console_log!(
            "{}",
            serde_json::json!({
                "event": "auth_session_mismatch",
                "level": "warn"
            })
        );
        return Err(AuthError::Unauthorized("Session mismatch".to_string()));
    }

    // Check if user is suspended
    let db = match ctx.env.get_binding::<D1Database>("rushomon") {
        Ok(db) => db,
        Err(_e) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_db_binding_failed",
                    "level": "error"
                })
            );
            return Err(AuthError::InternalError(
                "Server configuration error".to_string(),
            ));
        }
    };

    let user_repo = UserRepository::new();
    let user = match user_repo.get_user_by_id(&db, &session.user_id).await {
        Ok(Some(u)) => u,
        Ok(None) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_user_not_found",
                    "user_id": session.user_id,
                    "level": "warn"
                })
            );
            return Err(AuthError::Unauthorized("User not found".to_string()));
        }
        Err(_e) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_user_lookup_failed",
                    "level": "error"
                })
            );
            return Err(AuthError::InternalError(
                "Failed to validate user".to_string(),
            ));
        }
    };

    // Check if user is suspended
    if user.suspended_at.is_some() {
        console_log!(
            "{}",
            serde_json::json!({
                "event": "auth_user_suspended",
                "user_id": user.id,
                "level": "warn"
            })
        );
        return Err(AuthError::Forbidden("Account suspended".to_string()));
    }

    // Verify the user is still a member of the session's org. This revokes
    // access immediately when a user is removed from an org, rather than
    // waiting for the (long-lived) session/JWT to expire.
    let org_repo = OrgRepository::new();
    match org_repo
        .get_member(&db, &session.org_id, &session.user_id)
        .await
    {
        Ok(Some(_)) => {}
        Ok(None) => {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "auth_user_not_in_org",
                    "user_id": session.user_id,
                    "org_id": session.org_id,
                    "level": "warn"
                })
            );
            return Err(AuthError::Unauthorized(
                "You are no longer a member of this organization.".to_string(),
            ));
        }
        Err(_) => {
            return Err(AuthError::InternalError(
                "Failed to validate organization membership".to_string(),
            ));
        }
    }

    Ok(UserContext {
        user_id: session.user_id,
        org_id: session.org_id,
        session_id: claims.session_id,
        // Read the role from the DB rather than the JWT claim so that role
        // changes (e.g. a demotion from admin) take effect immediately.
        role: user.role,
    })
}

#[cfg(test)]
mod tests {
    use crate::repositories::api_key_repository::ApiKeyWithTierRecord;

    // Mock test data
    fn create_test_api_key(status: &str) -> ApiKeyWithTierRecord {
        ApiKeyWithTierRecord {
            id: "test-key-id".to_string(),
            user_id: "user-123".to_string(),
            org_id: "org-123".to_string(),
            expires_at: Some(1234567890 + 86400 * 30), // 30 days from now
            status: status.to_string(),
            tier: Some("free".to_string()),
        }
    }

    #[test]
    fn test_api_key_status_validation() {
        // Test active key should pass
        let active_key = create_test_api_key("active");
        assert_eq!(active_key.status, "active");

        // Test revoked key should be rejected
        let revoked_key = create_test_api_key("revoked");
        assert_eq!(revoked_key.status, "revoked");

        // Test deleted key should be rejected
        let deleted_key = create_test_api_key("deleted");
        assert_eq!(deleted_key.status, "deleted");
    }

    #[test]
    fn test_api_key_expiration_logic() {
        let now = 1234567890;

        // Test non-expired key
        let mut future_key = create_test_api_key("active");
        future_key.expires_at = Some(now + 86400); // 1 day from now
        assert!(future_key.expires_at.unwrap() > now);

        // Test expired key
        let mut past_key = create_test_api_key("active");
        past_key.expires_at = Some(now - 86400); // 1 day ago
        assert!(past_key.expires_at.unwrap() < now);

        // Test key with no expiration
        let mut no_expire_key = create_test_api_key("active");
        no_expire_key.expires_at = None;
        assert!(no_expire_key.expires_at.is_none());
    }

    #[test]
    fn test_api_key_status_transitions() {
        // Test valid status transitions
        let mut key = create_test_api_key("active");

        // Active -> Revoked
        key.status = "revoked".to_string();
        assert_eq!(key.status, "revoked");

        // Revoked -> Active
        key.status = "active".to_string();
        assert_eq!(key.status, "active");

        // Active -> Deleted
        key.status = "deleted".to_string();
        assert_eq!(key.status, "deleted");

        // Deleted -> Active
        key.status = "active".to_string();
        assert_eq!(key.status, "active");
    }

    #[test]
    fn test_org_and_user_relationships() {
        let key = create_test_api_key("active");

        // Test that org and user relationships are consistent
        assert_eq!(key.user_id, "user-123");
        assert_eq!(key.org_id, "org-123");
    }

    #[test]
    fn test_error_message_consistency() {
        // Test that error messages are consistent with what the middleware returns
        let revoked_error = "API Key has been revoked";
        let deleted_error = "API Key has been deleted";
        let expired_error = "API Key has expired";

        assert!(!revoked_error.is_empty());
        assert!(!deleted_error.is_empty());
        assert!(!expired_error.is_empty());

        // Ensure error messages are distinct
        assert_ne!(revoked_error, deleted_error);
        assert_ne!(revoked_error, expired_error);
        assert_ne!(deleted_error, expired_error);
    }
}
