use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

mod common;
use common::*;

struct CustomDomainFixture {
    member_client: Client,
    host_client: Client,
    user_id: String,
    org_id: String,
    hostname: String,
}

fn execute_d1(sql: &str) {
    let output = std::process::Command::new("wrangler")
        .args(["d1", "execute", "rushomon", "--local", "--command", sql])
        .output()
        .expect("failed to execute wrangler d1");
    assert!(
        output.status.success(),
        "wrangler d1 execute failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn kv_keys_with_prefix(prefix: &str) -> Vec<String> {
    let output = std::process::Command::new("wrangler")
        .args([
            "kv",
            "key",
            "list",
            "--binding",
            "URL_MAPPINGS",
            "--preview",
            "--prefix",
            prefix,
            "--local",
        ])
        .output()
        .expect("failed to execute wrangler kv key list");
    assert!(
        output.status.success(),
        "wrangler kv key list failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let entries: Vec<Value> = serde_json::from_str(&stdout).unwrap();
    entries
        .iter()
        .filter_map(|entry| entry["name"].as_str().map(str::to_string))
        .collect()
}

fn kv_key_exists(key: &str) -> bool {
    kv_keys_with_prefix(key).iter().any(|name| name == key)
}

fn kv_key_value(key: &str) -> Option<Value> {
    let output = std::process::Command::new("wrangler")
        .args([
            "kv",
            "key",
            "get",
            key,
            "--binding",
            "URL_MAPPINGS",
            "--preview",
            "--local",
            "--text",
        ])
        .output()
        .expect("failed to execute wrangler kv key get");
    assert!(
        output.status.success(),
        "wrangler kv key get failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let trimmed = stdout.trim();
    if trimmed == "Value not found" {
        return None;
    }
    Some(serde_json::from_str(trimmed).expect("KV value should be JSON"))
}

fn kv_forward_query_params(key: &str) -> Option<bool> {
    kv_key_value(key).and_then(|value| value["forward_query_params"].as_bool())
}

fn seed_active_custom_domain(org_id: &str, hostname: &str, id_suffix: &str) {
    execute_d1(&format!(
        "INSERT INTO custom_domains (id, org_id, hostname, status, cf_hostname_id, ssl_status, created_at, verified_at) VALUES ('cd-{id_suffix}', '{org_id}', '{hostname}', 'active', NULL, 'active', 1, 1)"
    ));
}

fn seed_owned_org(user_id: &str, suffix: &str, tier: &str) -> String {
    let org_id = format!("org-{suffix}");
    let billing_account_id = format!("ba-{suffix}");
    execute_d1(&format!(
        "INSERT INTO billing_accounts (id, owner_user_id, tier, created_at) VALUES ('{billing_account_id}', '{user_id}', '{tier}', 1); INSERT INTO organizations (id, name, slug, created_at, created_by, billing_account_id) VALUES ('{org_id}', 'KV Lifecycle {suffix}', 'org-{suffix}', 1, '{user_id}', '{billing_account_id}'); INSERT INTO org_members (org_id, user_id, role, joined_at) VALUES ('{org_id}', '{user_id}', 'owner', 1)"
    ));
    org_id
}

async fn switch_active_org(client: &Client, org_id: &str) {
    let response = client
        .post(format!("{}/api/auth/switch-org", BASE_URL))
        .json(&json!({"org_id": org_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

fn assert_link_kv_state(fixture: &CustomDomainFixture, short_code: &str, expected: bool) {
    let domain_key = format!("{}:{}", fixture.hostname, short_code);
    assert_eq!(
        kv_key_exists(short_code),
        expected,
        "unexpected bare KV state for {short_code}"
    );
    assert_eq!(
        kv_key_exists(&domain_key),
        expected,
        "unexpected custom-domain KV state for {domain_key}"
    );
}

fn custom_host_client(hostname: &str) -> Client {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .resolve(
            hostname,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8787),
        )
        .build()
        .unwrap()
}

fn custom_url(hostname: &str, short_code: &str) -> String {
    format!("http://{hostname}:8787/{short_code}")
}

async fn create_custom_domain_fixture() -> CustomDomainFixture {
    let admin_client = authenticated_client();
    let member_client = create_mock_oauth_user_client().await;

    let me_response = member_client
        .get(format!("{}/api/auth/me", BASE_URL))
        .send()
        .await
        .unwrap();
    assert_eq!(me_response.status(), StatusCode::OK);
    let me: Value = me_response.json().await.unwrap();
    let user_id = me["id"].as_str().unwrap().to_string();
    let org_id = me["org_id"].as_str().unwrap().to_string();

    let billing_response = member_client
        .get(format!("{}/api/billing/status", BASE_URL))
        .send()
        .await
        .unwrap();
    assert_eq!(billing_response.status(), StatusCode::OK);
    let billing: Value = billing_response.json().await.unwrap();
    let billing_account_id = billing["billing_account_id"].as_str().unwrap();

    let tier_response = admin_client
        .put(format!(
            "{}/api/admin/billing-accounts/{}/tier",
            BASE_URL, billing_account_id
        ))
        .json(&json!({"tier": "unlimited"}))
        .send()
        .await
        .unwrap();
    assert_eq!(tier_response.status(), StatusCode::OK);

    let suffix = unique_short_code("kv").to_lowercase();
    let hostname = format!("go-{suffix}.example.test");
    seed_active_custom_domain(&org_id, &hostname, &suffix);

    let host_client = custom_host_client(&hostname);
    CustomDomainFixture {
        member_client,
        host_client,
        user_id,
        org_id,
        hostname,
    }
}

async fn create_org_lifecycle_custom_domain_fixture() -> CustomDomainFixture {
    let member_client = create_mock_oauth_user_client().await;
    let me_response = member_client
        .get(format!("{}/api/auth/me", BASE_URL))
        .send()
        .await
        .unwrap();
    assert_eq!(me_response.status(), StatusCode::OK);
    let me: Value = me_response.json().await.unwrap();
    let user_id = me["id"].as_str().unwrap().to_string();

    let suffix = unique_short_code("lifecycle").to_lowercase();
    let org_id = seed_owned_org(&user_id, &format!("source{suffix}"), "unlimited");
    let hostname = format!("go-{suffix}.example.test");
    seed_active_custom_domain(&org_id, &hostname, &suffix);
    switch_active_org(&member_client, &org_id).await;

    let host_client = custom_host_client(&hostname);
    CustomDomainFixture {
        member_client,
        host_client,
        user_id,
        org_id,
        hostname,
    }
}

async fn create_fixture_link(
    fixture: &CustomDomainFixture,
    destination_url: &str,
    is_template: bool,
) -> Value {
    let response = fixture
        .member_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": destination_url,
            "is_template": is_template,
            "custom_domain": fixture.hostname,
            "redirect_type": if is_template { "307" } else { "301" }
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "create response: {text}");
    serde_json::from_str(&text).unwrap()
}

fn assert_not_found(response: &reqwest::Response) {
    assert_eq!(response.status(), StatusCode::FOUND);
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(location.ends_with("/404"), "location: {location}");
}

async fn assert_both_not_found(fixture: &CustomDomainFixture, short_code: &str) {
    let bare_response = test_client()
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_not_found(&bare_response);

    let custom_response = fixture
        .host_client
        .get(custom_url(&fixture.hostname, short_code))
        .send()
        .await
        .unwrap();
    assert_not_found(&custom_response);
}

async fn assert_both_redirect(
    fixture: &CustomDomainFixture,
    short_code: &str,
    expected_status: StatusCode,
    expected_location: &str,
) {
    let bare_response = test_client()
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(bare_response.status(), expected_status);
    assert_eq!(
        bare_response
            .headers()
            .get(reqwest::header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap(),
        expected_location
    );

    let custom_response = fixture
        .host_client
        .get(custom_url(&fixture.hostname, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(custom_response.status(), expected_status);
    assert_eq!(
        custom_response
            .headers()
            .get(reqwest::header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap(),
        expected_location
    );
}

async fn admin_set_link_status(link_id: &str, status: &str) {
    let response = authenticated_client()
        .put(format!("{}/api/admin/links/{}", BASE_URL, link_id))
        .json(&json!({"status": status}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_custom_domain_admin_status_sync() {
    let fixture = create_custom_domain_fixture().await;

    let static_destination = format!(
        "https://example.com/custom-static-{}",
        unique_short_code("dest")
    );
    let static_link = create_fixture_link(&fixture, &static_destination, false).await;
    let static_id = static_link["id"].as_str().unwrap();
    let static_code = static_link["short_code"].as_str().unwrap();

    let template_destination = "https://example.com/custom-template";
    let template_link = create_fixture_link(&fixture, template_destination, true).await;
    let template_id = template_link["id"].as_str().unwrap();
    let template_code = template_link["short_code"].as_str().unwrap();

    assert_link_kv_state(&fixture, static_code, true);
    assert_link_kv_state(&fixture, template_code, true);
    assert_both_redirect(
        &fixture,
        static_code,
        StatusCode::MOVED_PERMANENTLY,
        &static_destination,
    )
    .await;
    assert_both_redirect(
        &fixture,
        template_code,
        StatusCode::TEMPORARY_REDIRECT,
        template_destination,
    )
    .await;

    admin_set_link_status(static_id, "disabled").await;
    admin_set_link_status(template_id, "disabled").await;
    assert_link_kv_state(&fixture, static_code, false);
    assert_link_kv_state(&fixture, template_code, false);
    assert_both_not_found(&fixture, static_code).await;
    assert_both_not_found(&fixture, template_code).await;

    admin_set_link_status(static_id, "active").await;
    admin_set_link_status(template_id, "active").await;
    assert_link_kv_state(&fixture, static_code, true);
    assert_link_kv_state(&fixture, template_code, true);
    assert_both_redirect(
        &fixture,
        static_code,
        StatusCode::MOVED_PERMANENTLY,
        &static_destination,
    )
    .await;
    assert_both_redirect(
        &fixture,
        template_code,
        StatusCode::TEMPORARY_REDIRECT,
        template_destination,
    )
    .await;
}

#[tokio::test]
async fn test_custom_domain_blacklist_cascade_sync() {
    let fixture = create_custom_domain_fixture().await;
    let blocked_domain = format!(
        "blocked-{}.example.com",
        unique_short_code("dom").to_lowercase()
    );
    let destination = format!("https://{blocked_domain}/landing");
    let link = create_fixture_link(&fixture, &destination, false).await;
    let short_code = link["short_code"].as_str().unwrap();
    assert_link_kv_state(&fixture, short_code, true);

    assert_both_redirect(
        &fixture,
        short_code,
        StatusCode::MOVED_PERMANENTLY,
        &destination,
    )
    .await;

    let admin_client = authenticated_client();
    let block_response = admin_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&json!({
            "destination": blocked_domain,
            "match_type": "domain",
            "reason": "custom domain KV regression test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);
    let block_body: Value = block_response.json().await.unwrap();
    assert_eq!(block_body["blocked_links"], 1);
    assert_link_kv_state(&fixture, short_code, false);

    assert_both_not_found(&fixture, short_code).await;
}

#[tokio::test]
async fn test_custom_domain_user_suspension_sync() {
    let fixture = create_custom_domain_fixture().await;
    let destination = format!(
        "https://example.com/suspend-custom-{}",
        unique_short_code("dest")
    );
    let link = create_fixture_link(&fixture, &destination, false).await;
    let short_code = link["short_code"].as_str().unwrap();
    assert_link_kv_state(&fixture, short_code, true);

    assert_both_redirect(
        &fixture,
        short_code,
        StatusCode::MOVED_PERMANENTLY,
        &destination,
    )
    .await;

    let admin_client = authenticated_client();
    let suspend_response = admin_client
        .put(format!(
            "{}/api/admin/users/{}/suspend",
            BASE_URL, fixture.user_id
        ))
        .json(&json!({"reason": "custom domain KV regression test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(suspend_response.status(), StatusCode::OK);
    let suspend_body: Value = suspend_response.json().await.unwrap();
    assert_eq!(suspend_body["disabled_links"], 1);
    assert_link_kv_state(&fixture, short_code, false);

    assert_both_not_found(&fixture, short_code).await;

    let unsuspend_response = admin_client
        .put(format!(
            "{}/api/admin/users/{}/unsuspend",
            BASE_URL, fixture.user_id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(unsuspend_response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_custom_domain_admin_user_delete_sync() {
    let fixture = create_custom_domain_fixture().await;
    let destination = format!(
        "https://example.com/delete-user-custom-{}",
        unique_short_code("dest")
    );
    let link = create_fixture_link(&fixture, &destination, false).await;
    let short_code = link["short_code"].as_str().unwrap().to_string();
    assert_link_kv_state(&fixture, &short_code, true);

    assert_both_redirect(
        &fixture,
        &short_code,
        StatusCode::MOVED_PERMANENTLY,
        &destination,
    )
    .await;

    let delete_response = authenticated_client()
        .delete(format!("{}/api/admin/users/{}", BASE_URL, fixture.user_id))
        .json(&json!({"confirmation": "DELETE"}))
        .send()
        .await
        .unwrap();
    assert_eq!(delete_response.status(), StatusCode::OK);
    assert_link_kv_state(&fixture, &short_code, false);

    assert_both_not_found(&fixture, &short_code).await;
}

#[tokio::test]
async fn test_custom_domain_admin_link_delete_sync() {
    let fixture = create_custom_domain_fixture().await;
    let destination = format!(
        "https://example.com/delete-link-custom-{}",
        unique_short_code("dest")
    );
    let link = create_fixture_link(&fixture, &destination, false).await;
    let link_id = link["id"].as_str().unwrap();
    let short_code = link["short_code"].as_str().unwrap();
    assert_link_kv_state(&fixture, short_code, true);

    assert_both_redirect(
        &fixture,
        short_code,
        StatusCode::MOVED_PERMANENTLY,
        &destination,
    )
    .await;

    let delete_response = authenticated_client()
        .delete(format!("{}/api/admin/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();
    assert_eq!(delete_response.status(), StatusCode::OK);
    assert_link_kv_state(&fixture, short_code, false);

    assert_both_not_found(&fixture, short_code).await;
}

#[tokio::test]
async fn test_custom_domain_delete_removes_stale_nonactive_link_keys() {
    let fixture = create_custom_domain_fixture().await;
    let destination = format!(
        "https://example.com/domain-delete-custom-{}",
        unique_short_code("dest")
    );
    let link = create_fixture_link(&fixture, &destination, false).await;
    let link_id = link["id"].as_str().unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    assert_both_redirect(
        &fixture,
        short_code,
        StatusCode::MOVED_PERMANENTLY,
        &destination,
    )
    .await;

    let domain_key = format!("{}:{}", fixture.hostname, short_code);
    assert_link_kv_state(&fixture, short_code, true);

    execute_d1(&format!(
        "UPDATE links SET status = 'disabled' WHERE id = '{link_id}'"
    ));
    assert!(
        kv_key_exists(&domain_key),
        "direct D1 status change should leave the KV key stale"
    );

    let delete_response = fixture
        .member_client
        .delete(format!(
            "{}/api/orgs/{}/domains/{}",
            BASE_URL, fixture.org_id, fixture.hostname
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(delete_response.status(), StatusCode::OK);
    assert!(
        !kv_key_exists(&domain_key),
        "custom-domain KV key should be removed for non-active links"
    );
    assert!(
        kv_key_exists(short_code),
        "domain deletion should not remove the default-domain KV key"
    );

    let custom_response = fixture
        .host_client
        .get(custom_url(&fixture.hostname, short_code))
        .send()
        .await
        .unwrap();
    assert_not_found(&custom_response);
}

#[tokio::test]
async fn test_org_delete_removes_custom_domain_kv_mappings() {
    let fixture = create_org_lifecycle_custom_domain_fixture().await;
    let inactive_suffix = unique_short_code("inactivedel").to_lowercase();
    let inactive_hostname = format!("inactive-{inactive_suffix}.example.test");
    seed_active_custom_domain(&fixture.org_id, &inactive_hostname, &inactive_suffix);

    let static_link = create_fixture_link(
        &fixture,
        &format!(
            "https://example.com/org-delete-static-{}",
            unique_short_code("dest")
        ),
        false,
    )
    .await;
    let template_link =
        create_fixture_link(&fixture, "https://example.com/org-delete-template", true).await;
    let stale_disabled_link = create_fixture_link(
        &fixture,
        &format!(
            "https://example.com/org-delete-disabled-{}",
            unique_short_code("dest")
        ),
        false,
    )
    .await;
    let stale_disabled_id = stale_disabled_link["id"].as_str().unwrap();
    execute_d1(&format!(
        "UPDATE links SET status = 'disabled' WHERE id = '{stale_disabled_id}'"
    ));

    let static_code = static_link["short_code"].as_str().unwrap();
    let template_code = template_link["short_code"].as_str().unwrap();
    let stale_disabled_code = stale_disabled_link["short_code"].as_str().unwrap();

    for short_code in [static_code, template_code, stale_disabled_code] {
        assert_link_kv_state(&fixture, short_code, true);
        let inactive_domain_key = format!("{inactive_hostname}:{short_code}");
        assert!(
            kv_key_exists(&inactive_domain_key),
            "inactive-domain KV key should exist before deletion for {inactive_domain_key}"
        );
    }

    execute_d1(&format!(
        "UPDATE custom_domains SET status = 'inactive_downgrade' WHERE org_id = '{}' AND hostname = '{inactive_hostname}'",
        fixture.org_id
    ));

    let delete_response = fixture
        .member_client
        .delete(format!("{}/api/orgs/{}", BASE_URL, fixture.org_id))
        .json(&json!({"action": "delete"}))
        .send()
        .await
        .unwrap();
    let status = delete_response.status();
    let text = delete_response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "delete response: {text}");

    for short_code in [static_code, template_code, stale_disabled_code] {
        let domain_key = format!("{}:{}", fixture.hostname, short_code);
        let inactive_domain_key = format!("{inactive_hostname}:{short_code}");
        assert!(
            !kv_key_exists(short_code),
            "bare KV key should be removed for {short_code}"
        );
        assert!(
            !kv_key_exists(&domain_key),
            "custom-domain KV key should be removed for {domain_key}"
        );
        assert!(
            !kv_key_exists(&inactive_domain_key),
            "inactive-domain KV key should be removed for {inactive_domain_key}"
        );
    }
}

#[tokio::test]
async fn test_org_migrate_moves_custom_domain_kv_mappings() {
    let fixture = create_org_lifecycle_custom_domain_fixture().await;
    let suffix = unique_short_code("migrateorg").to_lowercase();
    let target_org_id = seed_owned_org(&fixture.user_id, &format!("target{suffix}"), "unlimited");
    let target_hostname = format!("target-{suffix}.example.test");
    seed_active_custom_domain(&target_org_id, &target_hostname, &format!("target{suffix}"));
    execute_d1(&format!(
        "UPDATE organizations SET forward_query_params = 1 WHERE id = '{target_org_id}'"
    ));

    switch_active_org(&fixture.member_client, &target_org_id).await;
    let unrelated_response = fixture
        .member_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": format!(
                "https://example.com/unrelated-target-{}",
                unique_short_code("dest")
            ),
            "forward_query_params": false,
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();
    let status = unrelated_response.status();
    let text = unrelated_response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "create response: {text}");
    let unrelated_target_link: Value = serde_json::from_str(&text).unwrap();
    let unrelated_target_code = unrelated_target_link["short_code"].as_str().unwrap();
    assert_eq!(
        kv_forward_query_params(unrelated_target_code),
        Some(false),
        "an explicit per-link forward-query setting should override the target org default"
    );

    switch_active_org(&fixture.member_client, &fixture.org_id).await;

    let inactive_suffix = unique_short_code("inactivemig").to_lowercase();
    let inactive_hostname = format!("inactive-{inactive_suffix}.example.test");
    seed_active_custom_domain(&fixture.org_id, &inactive_hostname, &inactive_suffix);

    let active_static_link = create_fixture_link(
        &fixture,
        &format!(
            "https://example.com/org-migrate-static-{}",
            unique_short_code("dest")
        ),
        false,
    )
    .await;
    let active_template_link =
        create_fixture_link(&fixture, "https://example.com/org-migrate-template", true).await;
    let disabled_link = create_fixture_link(
        &fixture,
        &format!(
            "https://example.com/org-migrate-disabled-{}",
            unique_short_code("dest")
        ),
        false,
    )
    .await;
    let blocked_link = create_fixture_link(
        &fixture,
        &format!(
            "https://example.com/org-migrate-blocked-{}",
            unique_short_code("dest")
        ),
        false,
    )
    .await;

    let disabled_id = disabled_link["id"].as_str().unwrap();
    let blocked_id = blocked_link["id"].as_str().unwrap();
    admin_set_link_status(disabled_id, "disabled").await;
    admin_set_link_status(blocked_id, "blocked").await;

    let active_static_code = active_static_link["short_code"].as_str().unwrap();
    let active_template_code = active_template_link["short_code"].as_str().unwrap();
    let disabled_code = disabled_link["short_code"].as_str().unwrap();
    let blocked_code = blocked_link["short_code"].as_str().unwrap();

    for short_code in [active_static_code, active_template_code] {
        assert_link_kv_state(&fixture, short_code, true);
        let inactive_domain_key = format!("{inactive_hostname}:{short_code}");
        assert!(
            kv_key_exists(&inactive_domain_key),
            "inactive-domain KV key should exist before migration for {inactive_domain_key}"
        );
    }
    for short_code in [disabled_code, blocked_code] {
        assert_link_kv_state(&fixture, short_code, false);
    }

    execute_d1(&format!(
        "UPDATE custom_domains SET status = 'inactive_downgrade' WHERE org_id = '{}' AND hostname = '{inactive_hostname}'",
        fixture.org_id
    ));

    let migrate_response = fixture
        .member_client
        .delete(format!("{}/api/orgs/{}", BASE_URL, fixture.org_id))
        .json(&json!({
            "action": "migrate",
            "target_org_id": target_org_id
        }))
        .send()
        .await
        .unwrap();
    let status = migrate_response.status();
    let text = migrate_response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "migrate response: {text}");

    for short_code in [
        active_static_code,
        active_template_code,
        disabled_code,
        blocked_code,
    ] {
        let source_domain_key = format!("{}:{}", fixture.hostname, short_code);
        let inactive_domain_key = format!("{inactive_hostname}:{short_code}");
        assert!(
            !kv_key_exists(&source_domain_key),
            "source-domain KV key should be removed for {source_domain_key}"
        );
        assert!(
            !kv_key_exists(&inactive_domain_key),
            "inactive-domain KV key should be removed for {inactive_domain_key}"
        );
    }

    for short_code in [active_static_code, active_template_code] {
        let target_domain_key = format!("{}:{}", target_hostname, short_code);
        assert!(
            kv_key_exists(short_code),
            "bare KV key should exist for migrated active link {short_code}"
        );
        assert!(
            kv_key_exists(&target_domain_key),
            "target-domain KV key should exist for migrated active link {target_domain_key}"
        );
        assert_eq!(
            kv_forward_query_params(short_code),
            Some(true),
            "migrated bare mapping should use the target org forward-query default"
        );
        assert_eq!(
            kv_forward_query_params(&target_domain_key),
            Some(true),
            "migrated target-domain mapping should use the target org forward-query default"
        );
    }

    for short_code in [disabled_code, blocked_code] {
        let target_domain_key = format!("{}:{}", target_hostname, short_code);
        assert!(
            !kv_key_exists(short_code),
            "bare KV key should not exist for migrated non-active link {short_code}"
        );
        assert!(
            !kv_key_exists(&target_domain_key),
            "target-domain KV key should not exist for migrated non-active link {target_domain_key}"
        );
    }

    assert_eq!(
        kv_forward_query_params(unrelated_target_code),
        Some(false),
        "migration must not rewrite unrelated target-org links"
    );

    for link_id in [
        active_static_link["id"].as_str().unwrap(),
        active_template_link["id"].as_str().unwrap(),
        disabled_id,
        blocked_id,
    ] {
        let rows = d1_query(&format!(
            "SELECT custom_domain FROM links WHERE id = '{link_id}'"
        ))
        .expect("migrated link query should succeed");
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0]["custom_domain"].is_null(),
            "migrated link custom_domain should be cleared"
        );
    }
}
