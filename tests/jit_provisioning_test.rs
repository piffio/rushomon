//! End-to-end tests for domain-based JIT provisioning.
//!
//! These tests pin exact mock OAuth identities (deterministic repeat sign-in)
//! and seed verified org domains directly into D1, since DNS verification of
//! test domains is impossible. Domains and emails are unique per test to avoid
//! cross-test interference on the shared database — and deliberately never use
//! bare `test.local`/`gmail.com`, which would hijack unrelated sign-in flows.

use reqwest::StatusCode;
use serde_json::{Value, json};

mod common;
use common::*;

/// Generate test-unique identifiers for one scenario.
fn unique_ids(prefix: &str) -> (String, String, String, i64) {
    let suffix = unique_short_code(prefix).to_lowercase();
    let domain = format!("jit{suffix}.test");
    let email = format!("user@{domain}");
    // Derive a stable per-suffix GitHub id in a high range unlikely to collide
    // with the mock server's sequential counter (1000+).
    let gh_id = 900_000 + (suffix.len() as i64) + hash_suffix(&suffix);
    (suffix, domain, email, gh_id)
}

fn hash_suffix(s: &str) -> i64 {
    s.bytes()
        .fold(0i64, |acc, b| (acc * 31 + i64::from(b)) % 90_000)
}

async fn cleanup_overrides() {
    clear_mock_oauth_overrides().await;
}

// ─── 1. New-user JIT provisioning ────────────────────────────────────────────

#[tokio::test]
async fn test_jit_new_user_provisioning() {
    let (suffix, domain, email, gh_id) = unique_ids("nu");
    let Some(org_id) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&org_id, &domain));

    set_mock_github_identity(gh_id, &format!("jituser{suffix}"), &email).await;
    let (_client, token) = sign_in_with_github().await;
    cleanup_overrides().await;

    // Access token must be scoped to the JIT org, not some other org
    let claims = decode_jwt_payload(&token);
    assert_eq!(
        claims["org_id"].as_str(),
        Some(org_id.as_str()),
        "new JIT user's session should be scoped to the JIT org"
    );

    // Exactly one membership, in the JIT org, with the default member role
    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(count_membership(&org_id, &user_id), 1);
    assert_eq!(
        get_member_role(&org_id, &user_id).as_deref(),
        Some("member")
    );

    // No personal org: users.org_id points at the JIT org and there is no
    // second membership anywhere.
    let rows = d1_query(&format!(
        "SELECT COUNT(*) as count FROM org_members WHERE user_id = '{user_id}'"
    ))
    .unwrap();
    assert_eq!(rows[0]["count"].as_i64(), Some(1));
}

// ─── 2. Existing-user force-switch on sign-in ────────────────────────────────

#[tokio::test]
async fn test_jit_existing_user_force_switch() {
    let (suffix, domain, email, gh_id) = unique_ids("eu");
    let login = format!("jituser{suffix}");

    // First sign-in: no verified domain yet, so the user gets a personal org.
    set_mock_github_identity(gh_id, &login, &email).await;
    let (_client, first_token) = sign_in_with_github().await;
    let first_claims = decode_jwt_payload(&first_token);
    let personal_org = first_claims["org_id"].as_str().unwrap().to_string();

    // Now the corp org verifies the domain.
    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    // Second sign-in with the same identity: membership is created AND the
    // session switches to the JIT org even though the user has a personal org.
    set_mock_github_identity(gh_id, &login, &email).await;
    let (_client2, second_token) = sign_in_with_github().await;
    cleanup_overrides().await;

    let second_claims = decode_jwt_payload(&second_token);
    assert_ne!(personal_org, corp_org, "test setup sanity check");
    assert_eq!(
        second_claims["org_id"].as_str(),
        Some(corp_org.as_str()),
        "existing user must be force-switched to the JIT org on sign-in"
    );

    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(count_membership(&corp_org, &user_id), 1);
    // Personal-org membership is preserved — JIT adds, it doesn't move.
    assert_eq!(count_membership(&personal_org, &user_id), 1);
}

// ─── 3. Removal tombstone: no silent re-provisioning ────────────────────────

#[tokio::test]
async fn test_jit_removal_tombstone_blocks_rejoin() {
    let (suffix, domain, email, gh_id) = unique_ids("ts");
    let login = format!("jituser{suffix}");

    // User with a personal org first, then joined to corp via JIT.
    set_mock_github_identity(gh_id, &login, &email).await;
    sign_in_with_github().await;

    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    set_mock_github_identity(gh_id, &login, &email).await;
    sign_in_with_github().await;
    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(count_membership(&corp_org, &user_id), 1);

    // Owner removes them from the corp org.
    let response = authenticated_client()
        .delete(format!(
            "{}/api/orgs/{}/members/{}",
            BASE_URL, corp_org, user_id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(count_membership(&corp_org, &user_id), 0);

    // An exclusion tombstone must exist.
    let rows = d1_query(&format!(
        "SELECT COUNT(*) as count FROM org_member_exclusions WHERE org_id = '{corp_org}' AND user_id = '{user_id}'"
    ))
    .unwrap();
    assert_eq!(rows[0]["count"].as_i64(), Some(1));

    // Re-sign-in: JIT must NOT re-add them. The user still has their personal
    // org, so sign-in itself succeeds there.
    set_mock_github_identity(gh_id, &login, &email).await;
    let (_client3, token) = sign_in_with_github().await;
    cleanup_overrides().await;

    assert_eq!(
        count_membership(&corp_org, &user_id),
        0,
        "tombstoned user must not be re-provisioned"
    );
    let claims = decode_jwt_payload(&token);
    assert_ne!(
        claims["org_id"].as_str(),
        Some(corp_org.as_str()),
        "session must not be scoped to the org they were removed from"
    );
}

// ─── 4. Unblock restores auto-provisioning ──────────────────────────────────

#[tokio::test]
async fn test_jit_unblock_restores_provisioning() {
    let (suffix, domain, email, gh_id) = unique_ids("ub");
    let login = format!("jituser{suffix}");

    set_mock_github_identity(gh_id, &login, &email).await;
    sign_in_with_github().await;

    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    set_mock_github_identity(gh_id, &login, &email).await;
    sign_in_with_github().await;
    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(count_membership(&corp_org, &user_id), 1);

    // Remove + verify tombstoned.
    authenticated_client()
        .delete(format!(
            "{}/api/orgs/{}/members/{}",
            BASE_URL, corp_org, user_id
        ))
        .send()
        .await
        .unwrap();

    set_mock_github_identity(gh_id, &login, &email).await;
    sign_in_with_github().await;
    assert_eq!(count_membership(&corp_org, &user_id), 0);

    // Owner lifts the block via the exclusions API.
    let response = authenticated_client()
        .delete(format!(
            "{}/api/orgs/{}/member-exclusions/{}",
            BASE_URL, corp_org, user_id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Next sign-in re-provisions as before.
    set_mock_github_identity(gh_id, &login, &email).await;
    let (_c, token) = sign_in_with_github().await;
    cleanup_overrides().await;

    assert_eq!(
        count_membership(&corp_org, &user_id),
        1,
        "unblocked user should be re-provisioned"
    );
    let claims = decode_jwt_payload(&token);
    assert_eq!(claims["org_id"].as_str(), Some(corp_org.as_str()));
}

// ─── 5. Exclusion list endpoint authorization ───────────────────────────────

#[tokio::test]
async fn test_member_exclusions_requires_owner_or_admin() {
    let org_id = get_primary_test_org_id().await;
    let response = test_client()
        .get(format!(
            "{}/api/orgs/{}/member-exclusions",
            BASE_URL, org_id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // Owner can list (empty or not — the point is access).
    let response = authenticated_client()
        .get(format!(
            "{}/api/orgs/{}/member-exclusions",
            BASE_URL, org_id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert!(body["exclusions"].is_array());
}

// ─── 6. Unverified emails never provision ───────────────────────────────────

#[tokio::test]
async fn test_jit_unverified_email_no_provisioning() {
    let (suffix, domain, email, gh_id) = unique_ids("uv");
    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    // The email is present in the list but NOT verified.
    set_mock_oauth_identity(&json!({
        "provider": "github",
        "id": gh_id,
        "login": format!("jituser{suffix}"),
        "profile_email": email,
        "emails": [{ "email": email, "verified": false, "primary": true }],
    }))
    .await;
    sign_in_with_github().await;
    cleanup_overrides().await;

    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(
        count_membership(&corp_org, &user_id),
        0,
        "unverified email must not trigger JIT provisioning"
    );
}

// ─── 7. Public profile email is never trusted (the ceo@corp.com attack) ─────

#[tokio::test]
async fn test_github_profile_email_not_trusted() {
    let (suffix, domain, _email, gh_id) = unique_ids("atk");
    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    // Attacker sets their public profile email to the corporate domain, but
    // their only verified address is elsewhere.
    let attacker_target_email = format!("ceo@{domain}");
    let real_email = format!("attacker{suffix}@example.com");
    set_mock_oauth_identity(&json!({
        "provider": "github",
        "id": gh_id,
        "login": format!("jituser{suffix}"),
        "profile_email": attacker_target_email,
        "emails": [{ "email": real_email, "verified": true, "primary": true }],
    }))
    .await;
    let (_client, token) = sign_in_with_github().await;
    cleanup_overrides().await;

    let claims = decode_jwt_payload(&token);
    assert_ne!(
        claims["org_id"].as_str(),
        Some(corp_org.as_str()),
        "profile-email attack must not provision into the corp org"
    );

    // The account email is the verified address, never the profile claim.
    let user_id =
        get_user_id_by_email(&real_email).expect("user should exist under verified email");
    assert_eq!(count_membership(&corp_org, &user_id), 0);
    assert!(
        get_user_id_by_email(&attacker_target_email).is_none(),
        "no account should exist under the spoofed profile email"
    );
}

// ─── 8. Google unverified email does not provision ──────────────────────────

#[tokio::test]
async fn test_google_unverified_email_no_jit() {
    let (suffix, domain, email, _gh_id) = unique_ids("gg");
    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    set_mock_oauth_identity(&json!({
        "provider": "google",
        "sub": format!("g{suffix}"),
        "email": email,
        "email_verified": false,
    }))
    .await;

    // Drive the Google OAuth flow.
    let client = test_client();
    let authorize_response = client
        .get(format!("{}/api/auth/google", BASE_URL))
        .send()
        .await
        .unwrap();
    assert!(authorize_response.status().is_redirection());
    let authorize_url = authorize_response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    let state = url::Url::parse(&authorize_url)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned())
        })
        .unwrap();
    let code = format!("mock-google-code-{state}");
    let callback_url = format!(
        "{}/api/auth/callback?code={}&state={}",
        BASE_URL,
        urlencoding::encode(&code),
        urlencoding::encode(&state)
    );
    client.get(callback_url).send().await.unwrap();
    cleanup_overrides().await;

    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(
        count_membership(&corp_org, &user_id),
        0,
        "Google email_verified=false must not trigger JIT"
    );
}

// ─── 9. Member cap blocks sign-in entirely ──────────────────────────────────

#[tokio::test]
async fn test_jit_member_cap_blocks_signin() {
    let (suffix, domain, email, gh_id) = unique_ids("cap");
    let Some(corp_org) = seed_corp_org(&suffix, "business") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    // Business cap is 20. The seeded owner is 1; add 19 more members (cap
    // counts members + pending invitations, so 20 total seats are taken).
    let mut values = Vec::new();
    let mut user_values = Vec::new();
    for i in 0..19 {
        let uid = format!("capuser-{suffix}-{i}");
        user_values.push(format!(
            "('{uid}', 'capuser{i}@{domain}', 'Cap User', NULL, 'github', 'x{suffix}{i}', '{corp_org}', 'member', 1)"
        ));
        values.push(format!("('{corp_org}', '{uid}', 'member', 1)"));
    }
    assert!(d1_execute(&format!(
        "INSERT INTO users (id, email, name, avatar_url, oauth_provider, oauth_id, org_id, role, created_at) VALUES {}",
        user_values.join(",")
    )));
    assert!(d1_execute(&format!(
        "INSERT INTO org_members (org_id, user_id, role, joined_at) VALUES {}",
        values.join(",")
    )));

    let rows = d1_query(&format!(
        "SELECT COUNT(*) as count FROM org_members WHERE org_id = '{corp_org}'"
    ))
    .unwrap();
    assert_eq!(rows[0]["count"].as_i64(), Some(20));

    // Sign-in attempt: must be blocked with the member-limit error redirect,
    // and crucially no user row may be created.
    set_mock_github_identity(gh_id, &format!("jituser{suffix}"), &email).await;
    let response = attempt_github_sign_in().await;
    cleanup_overrides().await;

    assert!(response.status().is_redirection());
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(
        location.contains("error=org_member_limit"),
        "expected member-limit error redirect, got: {location}"
    );
    assert!(
        get_user_id_by_email(&email).is_none(),
        "blocked sign-in must not create a user row"
    );
    assert_eq!(count_membership(&corp_org, &format!("{gh_id}")), 0);
}

// ─── 10. Downgraded (free-tier) orgs do not provision ───────────────────────

#[tokio::test]
async fn test_jit_free_tier_no_provisioning() {
    let (suffix, domain, email, gh_id) = unique_ids("ft");
    let Some(corp_org) = seed_corp_org(&suffix, "free") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    set_mock_github_identity(gh_id, &format!("jituser{suffix}"), &email).await;
    let (_client, token) = sign_in_with_github().await;
    cleanup_overrides().await;

    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(
        count_membership(&corp_org, &user_id),
        0,
        "verified domain on a free-tier org must not provision (use-time tier check)"
    );
    // Sign-in itself succeeds — the user lands in their personal org.
    let claims = decode_jwt_payload(&token);
    assert_ne!(claims["org_id"].as_str(), Some(corp_org.as_str()));
}

// ─── 11. Pending invitation role is applied during JIT ──────────────────────

#[tokio::test]
async fn test_jit_invitation_role_applied() {
    let (suffix, domain, email, gh_id) = unique_ids("inv");
    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    // Owner creates an admin invitation for the soon-to-join email.
    let response = authenticated_client()
        .post(format!("{}/api/orgs/{}/invitations", BASE_URL, corp_org))
        .json(&json!({ "email": email, "role": "admin" }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "invitation creation should succeed"
    );

    // Sign-in via JIT: membership must carry the invitation's admin role,
    // and the invitation must be consumed.
    set_mock_github_identity(gh_id, &format!("jituser{suffix}"), &email).await;
    sign_in_with_github().await;
    cleanup_overrides().await;

    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(
        get_member_role(&corp_org, &user_id).as_deref(),
        Some("admin"),
        "JIT must apply the invitation role, not hardcoded member"
    );

    let rows = d1_query(&format!(
        "SELECT accepted_at FROM org_invitations WHERE org_id = '{corp_org}' AND email = '{email}'"
    ))
    .unwrap();
    assert!(
        rows[0]["accepted_at"].as_i64().is_some(),
        "invitation should be consumed during JIT"
    );
}

// ─── 12. Zero-membership sign-in is blocked without invitations ─────────────

#[tokio::test]
async fn test_zero_membership_signin_blocked() {
    let (suffix, domain, email, gh_id) = unique_ids("zm");
    let login = format!("jituser{suffix}");
    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    // JIT-native user: their ONLY membership is the corp org.
    set_mock_github_identity(gh_id, &login, &email).await;
    sign_in_with_github().await;
    let user_id = get_user_id_by_email(&email).expect("user row should exist");
    assert_eq!(count_membership(&corp_org, &user_id), 1);

    // Removed → tombstoned → zero memberships anywhere.
    authenticated_client()
        .delete(format!(
            "{}/api/orgs/{}/members/{}",
            BASE_URL, corp_org, user_id
        ))
        .send()
        .await
        .unwrap();

    set_mock_github_identity(gh_id, &login, &email).await;
    let response = attempt_github_sign_in().await;
    cleanup_overrides().await;

    assert!(response.status().is_redirection());
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(
        location.contains("error=no_org_membership"),
        "expected no-org-membership error redirect, got: {location}"
    );
    assert_eq!(count_membership(&corp_org, &user_id), 0);
}

// ─── 13. Zero-membership recovery through a pending invitation ──────────────

#[tokio::test]
async fn test_zero_membership_recovery_via_invitation() {
    let (suffix, domain, email, gh_id) = unique_ids("zr");
    let login = format!("jituser{suffix}");
    let Some(corp_org) = seed_corp_org(&suffix, "unlimited") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    set_mock_github_identity(gh_id, &login, &email).await;
    sign_in_with_github().await;
    let user_id = get_user_id_by_email(&email).expect("user row should exist");

    // Removed from their only org.
    authenticated_client()
        .delete(format!(
            "{}/api/orgs/{}/members/{}",
            BASE_URL, corp_org, user_id
        ))
        .send()
        .await
        .unwrap();

    // A second org invites them explicitly.
    let Some(other_org) = seed_corp_org(&format!("{suffix}b"), "unlimited") else {
        return;
    };
    let response = authenticated_client()
        .post(format!("{}/api/orgs/{}/invitations", BASE_URL, other_org))
        .json(&json!({ "email": email, "role": "member" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Sign-in: the fallback chain auto-accepts the invitation and lands the
    // user in the inviting org.
    set_mock_github_identity(gh_id, &login, &email).await;
    let (_client, token) = sign_in_with_github().await;
    cleanup_overrides().await;

    assert_eq!(
        count_membership(&other_org, &user_id),
        1,
        "pending invitation should be auto-accepted for zero-membership users"
    );
    let claims = decode_jwt_payload(&token);
    assert_eq!(claims["org_id"].as_str(), Some(other_org.as_str()));
}

// ─── 14. Concurrent challenges for the same domain coexist ──────────────────

#[tokio::test]
async fn test_concurrent_challenges_coexist() {
    let (suffix, domain, _email, _gh) = unique_ids("cc");
    let Some(org_a) = seed_corp_org(&format!("{suffix}a"), "unlimited") else {
        return;
    };
    let Some(org_b) = seed_corp_org(&format!("{suffix}b"), "unlimited") else {
        return;
    };

    let client = authenticated_client();
    for org in [&org_a, &org_b] {
        let response = client
            .post(format!("{}/api/orgs/{}/org-domains", BASE_URL, org))
            .json(&json!({ "domain": domain }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "both orgs should be able to hold a pending challenge"
        );
    }

    // Both rows must still exist — the second add must not delete the first.
    let rows = d1_query(&format!(
        "SELECT COUNT(*) as count FROM org_domains WHERE domain = '{domain}' AND is_verified = 0"
    ))
    .unwrap();
    assert_eq!(
        rows[0]["count"].as_i64(),
        Some(2),
        "concurrent pending challenges must coexist"
    );
}

// ─── 15. Domain deletion remains available after downgrade ──────────────────

#[tokio::test]
async fn test_delete_domain_allowed_on_free_tier() {
    let (suffix, domain, _email, _gh) = unique_ids("dd");
    let Some(corp_org) = seed_corp_org(&suffix, "free") else {
        return;
    };
    assert!(seed_verified_org_domain(&corp_org, &domain));

    // Add is tier-gated...
    let response = authenticated_client()
        .post(format!("{}/api/orgs/{}/org-domains", BASE_URL, corp_org))
        .json(&json!({ "domain": format!("other{suffix}.test") }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // ...but delete is not — a downgraded org must always be able to disable
    // provisioning.
    let response = authenticated_client()
        .delete(format!(
            "{}/api/orgs/{}/org-domains/{}",
            BASE_URL, corp_org, domain
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["message"].as_str(), Some("Domain removed"));

    let rows = d1_query(&format!(
        "SELECT COUNT(*) as count FROM org_domains WHERE domain = '{domain}'"
    ))
    .unwrap();
    assert_eq!(rows[0]["count"].as_i64(), Some(0));
}

// ─── 16. Verification tokens hidden from plain members ──────────────────────

#[tokio::test]
async fn test_verification_token_visibility() {
    let (suffix, domain, email, gh_id) = unique_ids("tv");
    let Some(corp_org) = seed_corp_org(&format!("{suffix}"), "unlimited") else {
        return;
    };

    // Owner adds a pending challenge.
    let response = authenticated_client()
        .post(format!("{}/api/orgs/{}/org-domains", BASE_URL, corp_org))
        .json(&json!({ "domain": domain }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Owner sees the token.
    let response = authenticated_client()
        .get(format!("{}/api/orgs/{}/org-domains", BASE_URL, corp_org))
        .send()
        .await
        .unwrap();
    let body: Value = response.json().await.unwrap();
    let owner_token = body["domains"][0]["verification_token"].as_str();
    assert!(
        owner_token.is_some(),
        "owner should see the verification token"
    );

    // A plain member does not. Create one via sign-in + direct membership seed.
    set_mock_github_identity(gh_id, &format!("jituser{suffix}"), &email).await;
    let (member_client, _token) = sign_in_with_github().await;
    cleanup_overrides().await;
    let member_id = get_user_id_by_email(&email).expect("member user exists");
    assert!(d1_execute(&format!(
        "INSERT INTO org_members (org_id, user_id, role, joined_at) VALUES ('{corp_org}', '{member_id}', 'member', 1)"
    )));

    let response = member_client
        .get(format!("{}/api/orgs/{}/org-domains", BASE_URL, corp_org))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert!(
        body["domains"][0]["verification_token"].is_null(),
        "plain members must not see verification tokens"
    );
    // Domain and status remain visible.
    assert_eq!(body["domains"][0]["domain"].as_str(), Some(domain.as_str()));
}
