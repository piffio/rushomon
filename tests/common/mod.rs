// Allow dead_code warnings - these functions are used across different test files
// but Rust's test compilation model treats each test file as a separate crate
#![allow(dead_code)]

use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};

/// The webhook secret injected into .dev.vars by run-integration-tests.sh
pub const POLAR_WEBHOOK_SECRET: &str = "test-polar-webhook-secret";

/// The price ID used to seed a fake cached_product row for webhook tests.
pub const TEST_PRICE_ID: &str = "price-test-pro-monthly";

/// The Polar product ID used for the test product row.
pub const TEST_POLAR_PRODUCT_ID: &str = "prod-test-pro-monthly";

/// Compute a Standard Webhooks HMAC-SHA256 signature string (`v1,<base64>`).
///
/// This mirrors the production `verify_polar_webhook_signature` signing algorithm
/// so integration tests can generate valid signatures without importing wasm-only crates.
pub fn sign_webhook_payload(body: &str, webhook_id: &str, timestamp: &str, secret: &str) -> String {
    let raw_secret = secret.strip_prefix("whsec_").unwrap_or(secret);
    let to_sign = format!("{}.{}.{}", webhook_id, timestamp, body);

    // Pure-Rust HMAC-SHA256 using only std — avoids pulling in extra deps in tests.
    // We replicate the algorithm using the RFC 2104 definition manually.
    let key = raw_secret.as_bytes();
    let msg = to_sign.as_bytes();

    // SHA-256 block size is 64 bytes
    const BLOCK_SIZE: usize = 64;

    // Pad/hash the key to block size
    let mut k = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        // Hash the key with SHA-256 if it's too long (unlikely for our test secrets)
        let hashed = sha256(key);
        k[..32].copy_from_slice(&hashed);
    } else {
        k[..key.len()].copy_from_slice(key);
    }

    // ipad and opad
    let mut ipad = [0u8; BLOCK_SIZE];
    let mut opad = [0u8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] = k[i] ^ 0x36;
        opad[i] = k[i] ^ 0x5c;
    }

    // Inner hash: SHA256(ipad || message)
    let mut inner = Vec::with_capacity(BLOCK_SIZE + msg.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(msg);
    let inner_hash = sha256(&inner);

    // Outer hash: SHA256(opad || inner_hash)
    let mut outer = Vec::with_capacity(BLOCK_SIZE + 32);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    let result = sha256(&outer);

    let b64 = base64_encode(&result);
    format!("v1,{}", b64)
}

/// Minimal pure-Rust SHA-256 implementation for test use only.
/// Uses the standard SHA-256 constants and message schedule.
fn sha256(data: &[u8]) -> [u8; 32] {
    // SHA-256 initial hash values (first 32 bits of fractional parts of square roots of first 8 primes)
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    // SHA-256 round constants (first 32 bits of fractional parts of cube roots of first 64 primes)
    let k: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    // Pre-processing: adding padding bits
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0x00);
    }
    // Append original length in bits as 64-bit big-endian
    for i in (0..8).rev() {
        msg.push(((bit_len >> (i * 8)) & 0xff) as u8);
    }

    // Process each 512-bit chunk
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut result = [0u8; 32];
    for (i, &word) in h.iter().enumerate() {
        let bytes = word.to_be_bytes();
        result[i * 4..i * 4 + 4].copy_from_slice(&bytes);
    }
    result
}

/// Base64 encode bytes (standard alphabet, no line breaks).
fn base64_encode(bytes: &[u8]) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut result = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i] as u32;
        let b1 = if i + 1 < bytes.len() {
            bytes[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < bytes.len() {
            bytes[i + 2] as u32
        } else {
            0
        };
        result.push(CHARS[((b0 >> 2) & 0x3f) as usize] as char);
        result.push(CHARS[(((b0 << 4) | (b1 >> 4)) & 0x3f) as usize] as char);
        result.push(if i + 1 < bytes.len() {
            CHARS[(((b1 << 2) | (b2 >> 6)) & 0x3f) as usize] as char
        } else {
            '='
        });
        result.push(if i + 2 < bytes.len() {
            CHARS[(b2 & 0x3f) as usize] as char
        } else {
            '='
        });
        i += 3;
    }
    result
}

/// Current Unix timestamp as a string (for webhook headers).
pub fn webhook_timestamp_now() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .to_string()
}

/// Generate a unique webhook message ID for each test call.
pub fn webhook_message_id(label: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    format!("msg-test-{}-{}", label, ts)
}

pub const BASE_URL: &str = "http://localhost:8787";

/// Helper to create a test HTTP client that doesn't follow redirects (unauthenticated)
pub fn test_client() -> Client {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// Helper to create an authenticated test client (convenience wrapper)
pub fn create_test_client() -> Client {
    authenticated_client()
}

/// Get the test JWT from environment variable
/// Panics if TEST_JWT is not set - run scripts/run-integration-tests.sh first
pub fn get_test_jwt() -> String {
    std::env::var("TEST_JWT").expect("TEST_JWT not set. Run: ./scripts/run-integration-tests.sh")
}

/// Get the user ID from the test JWT
/// The mock OAuth server generates user IDs starting at 1000, so the first test user is "1000"
pub fn get_test_user_id() -> String {
    "1000".to_string()
}

// Test user ID - matches the ID created during test setup
pub const TEST_USER_ID: &str = "1000";

/// Create an authenticated test client using JWT from environment
pub fn authenticated_client() -> Client {
    let jwt = get_test_jwt();
    let cookie = format!("rushomon_session={}", jwt);

    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .default_headers(reqwest::header::HeaderMap::from_iter([(
            reqwest::header::COOKIE,
            cookie.parse().unwrap(),
        )]))
        .build()
        .unwrap()
}

pub async fn create_mock_oauth_user_client() -> Client {
    let start_seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    while std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        == start_seconds
    {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let client = test_client();
    let authorize_response = client
        .get(format!("{}/api/auth/github", BASE_URL))
        .send()
        .await
        .unwrap();
    assert!(authorize_response.status().is_redirection());
    let authorize_url = authorize_response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .expect("OAuth authorize response should include a location");
    let state = url::Url::parse(authorize_url)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned())
        })
        .expect("OAuth authorize URL should include a state");
    let code = format!("mock-gh-code-{state}");
    let callback_url = format!(
        "{}/api/auth/callback?code={}&state={}",
        BASE_URL,
        urlencoding::encode(&code),
        urlencoding::encode(&state)
    );
    let callback_response = client.get(callback_url).send().await.unwrap();
    assert!(callback_response.status().is_redirection());
    let access_cookie = callback_response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("rushomon_access="))
        .expect("OAuth callback should set an access cookie");
    let token = access_cookie
        .trim_start_matches("rushomon_access=")
        .split(';')
        .next()
        .unwrap();
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::COOKIE,
        format!("rushomon_access={token}").parse().unwrap(),
    );
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .default_headers(headers)
        .build()
        .unwrap()
}

/// Helper to create a test link (authenticated) and return the response
pub async fn create_test_link(url: &str, title: Option<&str>) -> Response {
    let client = authenticated_client();
    let mut body = json!({
        "destination_url": url,
        "redirect_type": "301"
    });

    if let Some(t) = title {
        body["title"] = json!(t);
    }

    client
        .post(format!("{}/api/links", BASE_URL))
        .json(&body)
        .send()
        .await
        .expect("Failed to create test link")
}

/// Helper to extract short_code from create response
pub async fn create_link_and_get_code(url: &str) -> String {
    let response = create_test_link(url, None).await;
    let link: Value = response.json().await.unwrap();
    link["short_code"].as_str().unwrap().to_string()
}

/// Helper to create a test link and return error response (for testing blocked URLs)
pub async fn create_test_link_expect_error(url: &str, title: Option<&str>) -> String {
    let client = authenticated_client();
    let mut body = json!({
        "destination_url": url,
        "redirect_type": "301"
    });

    if let Some(t) = title {
        body["title"] = json!(t);
    }

    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&body)
        .send()
        .await
        .expect("Failed to create test link");

    let status = response.status();
    let text = response.text().await.unwrap();

    format!("Status: {}, Response: {}", status, text)
}

/// Get the primary org ID for the test user.
/// Uses GET /api/orgs and returns the first org where the user is an owner.
/// This is more reliable than GET /api/auth/me which reads from KV and can
/// return a stale org_id if switch-org was called by a parallel test.
pub async fn get_primary_test_org_id() -> String {
    let client = authenticated_client();
    let response = client
        .get(format!("{}/api/orgs", BASE_URL))
        .send()
        .await
        .expect("Failed to call /api/orgs");

    let body: Value = response
        .json()
        .await
        .expect("Failed to parse /api/orgs response");
    let orgs = body["orgs"].as_array().expect("orgs should be an array");

    // Return the first org where the user is owner — this is the primary/initial org
    orgs.iter()
        .find(|o| o["role"].as_str() == Some("owner"))
        .and_then(|o| o["id"].as_str())
        .expect("Test user should have at least one owned org")
        .to_string()
}

/// Generate a unique short code for testing
/// Uses timestamp to avoid collisions between test runs
pub fn unique_short_code(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    format!("{}{}", prefix, timestamp % 100000)
}

/// Get admin JWT token for testing admin functionality
/// Uses the existing test JWT from the integration test environment
pub async fn get_admin_jwt(_client: &Client, _base_url: &str) -> String {
    // For integration tests, we use the existing TEST_JWT
    // The test environment sets up an admin user automatically
    get_test_jwt()
}

/// Get regular user JWT token for testing user functionality
/// Uses the existing test JWT (integration tests use admin user for simplicity)
pub async fn get_user_jwt(_client: &Client, _base_url: &str) -> String {
    // For integration tests, we use the same TEST_JWT
    // In a real scenario, you'd create a separate user via OAuth
    get_test_jwt()
}

/// Get the billing test JWT from environment variable.
/// This is a second, non-admin user created during billing test setup.
/// Panics if TEST_BILLING_JWT is not set — run scripts/run-integration-tests.sh first.
pub fn get_billing_test_jwt() -> String {
    std::env::var("TEST_BILLING_JWT")
        .expect("TEST_BILLING_JWT not set. Run: ./scripts/run-integration-tests.sh")
}

/// Create an authenticated HTTP client for the dedicated billing test user.
/// This user is separate from the primary admin test user to avoid polluting shared state.
pub fn billing_test_client() -> Client {
    let jwt = get_billing_test_jwt();
    let cookie = format!("rushomon_session={}", jwt);

    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .default_headers(reqwest::header::HeaderMap::from_iter([(
            reqwest::header::COOKIE,
            cookie.parse().unwrap(),
        )]))
        .build()
        .unwrap()
}

/// Get the billing account ID for the billing test user via GET /api/billing/status.
/// Creates the billing account if it doesn't exist yet (lazy creation).
pub async fn get_billing_test_account_id() -> String {
    let client = billing_test_client();
    let response = client
        .get(format!("{}/api/billing/status", BASE_URL))
        .send()
        .await
        .expect("Failed to call /api/billing/status");

    assert_eq!(
        response.status(),
        StatusCode::OK,
        "billing/status should return 200 for billing test user"
    );

    let body: Value = response
        .json()
        .await
        .expect("Failed to parse billing/status");
    body["billing_account_id"]
        .as_str()
        .expect("billing_account_id should be present in billing/status response")
        .to_string()
}

/// Send a Polar webhook event to the running wrangler dev server with a valid signature.
/// Returns the HTTP response.
pub async fn send_signed_webhook(payload: &Value) -> reqwest::Response {
    let body_str = serde_json::to_string(payload).unwrap();
    let id = webhook_message_id("wh");
    let ts = webhook_timestamp_now();
    let sig = sign_webhook_payload(&body_str, &id, &ts, POLAR_WEBHOOK_SECRET);

    let client = test_client();
    client
        .post(format!("{}/api/billing/webhook", BASE_URL))
        .header("webhook-id", &id)
        .header("webhook-timestamp", &ts)
        .header("webhook-signature", &sig)
        .header("content-type", "application/json")
        .body(body_str)
        .send()
        .await
        .expect("Failed to send webhook")
}

/// Build a subscription.active webhook payload for the billing test user.
pub fn make_subscription_active_payload(
    billing_account_id: &str,
    polar_customer_id: &str,
    polar_subscription_id: &str,
    price_id: &str,
    current_period_end_iso: &str,
) -> Value {
    json!({
        "type": "subscription.active",
        "data": {
            "id": polar_subscription_id,
            "customer_id": polar_customer_id,
            "customer": {
                "external_id": billing_account_id
            },
            "prices": [{ "id": price_id }],
            "recurringInterval": "month",
            "status": "active",
            "cancel_at_period_end": false,
            "current_period_start": "2025-01-01T00:00:00Z",
            "current_period_end": current_period_end_iso,
            "ends_at": null,
            "amount": 999,
            "currency": "usd",
            "discount": null
        }
    })
}

/// Build a subscription.canceled webhook payload.
pub fn make_subscription_canceled_payload(
    billing_account_id: &str,
    polar_customer_id: &str,
    polar_subscription_id: &str,
    cancel_at_period_end: bool,
    current_period_end_iso: &str,
) -> Value {
    let status = if cancel_at_period_end {
        "active"
    } else {
        "canceled"
    };
    json!({
        "type": "subscription.canceled",
        "data": {
            "id": polar_subscription_id,
            "customer_id": polar_customer_id,
            "customer": {
                "external_id": billing_account_id
            },
            "status": status,
            "cancel_at_period_end": cancel_at_period_end,
            "current_period_start": "2025-01-01T00:00:00Z",
            "current_period_end": current_period_end_iso,
            "ends_at": null
        }
    })
}

/// Build a subscription.updated payload with cancel_at_period_end=true.
/// Used to simulate the Polar "cancel at period end" flow where the subscription
/// remains active until `current_period_end`, then the cron job downgrades.
pub fn make_subscription_updated_cancel_at_period_end_payload(
    billing_account_id: &str,
    polar_customer_id: &str,
    polar_subscription_id: &str,
    price_id: &str,
    current_period_end_iso: &str,
) -> Value {
    json!({
        "type": "subscription.updated",
        "data": {
            "id": polar_subscription_id,
            "customer_id": polar_customer_id,
            "customer": {
                "external_id": billing_account_id
            },
            "status": "active",
            "cancel_at_period_end": true,
            "current_period_start": "2025-01-01T00:00:00Z",
            "current_period_end": current_period_end_iso,
            "ends_at": null,
            "prices": [{"id": price_id}],
            "recurringInterval": "month",
            "amount": 999,
            "currency": "usd",
            "discount": null
        }
    })
}

/// Build a subscription.revoked webhook payload (always immediate downgrade).
pub fn make_subscription_revoked_payload(
    billing_account_id: &str,
    polar_customer_id: &str,
    polar_subscription_id: &str,
) -> Value {
    json!({
        "type": "subscription.revoked",
        "data": {
            "id": polar_subscription_id,
            "customer_id": polar_customer_id,
            "customer": {
                "external_id": billing_account_id
            },
            "status": "canceled",
            "cancel_at_period_end": false,
            "current_period_start": "2025-01-01T00:00:00Z",
            "current_period_end": "2025-02-01T00:00:00Z",
            "ends_at": null
        }
    })
}

// ─── JIT provisioning test harness ───────────────────────────────────────────

/// Resolve the D1 database name from wrangler.toml.
///
/// CI renames the database (`rushomon-test`) while local setups keep the
/// example name (`rushomon`), so the name must be read from the config rather
/// than hardcoded — otherwise every SQL seeding helper silently fails.
fn d1_database_name() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/wrangler.toml");
    if let Ok(contents) = std::fs::read_to_string(path) {
        for line in contents.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("database_name") {
                if let Some((_, value)) = rest.split_once('=') {
                    return value.trim().trim_matches('"').to_string();
                }
            }
        }
    }
    "rushomon".to_string()
}

/// Run a SQL statement against the local test D1 database via wrangler.
/// Returns false if wrangler is unavailable or the command fails.
pub fn d1_execute(sql: &str) -> bool {
    std::process::Command::new("wrangler")
        .args([
            "d1",
            "execute",
            &d1_database_name(),
            "--local",
            "--command",
            sql,
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Run a read-only SQL query against the local test D1 database and return
/// the result rows as JSON values. Returns `None` if wrangler is unavailable
/// or the output cannot be parsed.
pub fn d1_query(sql: &str) -> Option<Vec<Value>> {
    let output = std::process::Command::new("wrangler")
        .args([
            "d1",
            "execute",
            &d1_database_name(),
            "--local",
            "--command",
            sql,
            "--json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let parsed: Value = serde_json::from_slice(&output.stdout).ok()?;
    parsed.as_array()?.first()?["results"].as_array().cloned()
}

/// The mock OAuth server's base URL (must match run-integration-tests.sh).
pub const MOCK_OAUTH_URL: &str = "http://localhost:9999";

/// Pin the exact identity the mock OAuth server returns for a provider.
/// See `TestUserOverride` in src/bin/mock_oauth_server.rs.
pub async fn set_mock_oauth_identity(override_spec: &Value) {
    let response = test_client()
        .post(format!("{}/test/set-next-user", MOCK_OAUTH_URL))
        .json(override_spec)
        .send()
        .await
        .expect("failed to reach mock OAuth server");
    assert_eq!(
        response.status(),
        StatusCode::NO_CONTENT,
        "set-next-user should return 204"
    );
}

/// Clear all pinned mock OAuth identities.
pub async fn clear_mock_oauth_overrides() {
    let _ = test_client()
        .post(format!("{}/test/clear-overrides", MOCK_OAUTH_URL))
        .send()
        .await;
}

/// Pin a GitHub identity whose verified email list contains exactly one
/// verified primary address — the common case for JIT tests.
pub async fn set_mock_github_identity(id: i64, login: &str, email: &str) {
    set_mock_oauth_identity(&json!({
        "provider": "github",
        "id": id,
        "login": login,
        "profile_email": email,
        "emails": [{ "email": email, "verified": true, "primary": true }],
    }))
    .await;
}

/// Perform a full GitHub OAuth sign-in against the worker and return a client
/// carrying the access cookie, plus the raw access token for claim inspection.
///
/// Unlike `create_mock_oauth_user_client` this does not wait for a second
/// boundary — identity uniqueness is the caller's responsibility (typically
/// via `set_mock_oauth_identity`).
pub async fn sign_in_with_github() -> (Client, String) {
    let client = test_client();
    let authorize_response = client
        .get(format!("{}/api/auth/github", BASE_URL))
        .send()
        .await
        .unwrap();
    assert!(authorize_response.status().is_redirection());
    let authorize_url = authorize_response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .expect("OAuth authorize response should include a location")
        .to_string();
    let state = url::Url::parse(&authorize_url)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned())
        })
        .expect("OAuth authorize URL should include a state");
    let code = format!("mock-gh-code-{state}");
    let callback_url = format!(
        "{}/api/auth/callback?code={}&state={}",
        BASE_URL,
        urlencoding::encode(&code),
        urlencoding::encode(&state)
    );
    let callback_response = client.get(callback_url).send().await.unwrap();
    let access_cookie = callback_response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("rushomon_access="))
        .map(str::to_string);
    let Some(access_cookie) = access_cookie else {
        panic!(
            "OAuth callback should set an access cookie (status {})",
            callback_response.status()
        );
    };
    let token = access_cookie
        .trim_start_matches("rushomon_access=")
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::COOKIE,
        format!("rushomon_access={token}").parse().unwrap(),
    );
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .default_headers(headers)
        .build()
        .unwrap();
    (client, token)
}

/// Perform a full GitHub OAuth sign-in attempt and return the raw callback
/// response without asserting on cookies — used for sign-in blocking tests
/// where no cookie is issued.
pub async fn attempt_github_sign_in() -> Response {
    let client = test_client();
    let authorize_response = client
        .get(format!("{}/api/auth/github", BASE_URL))
        .send()
        .await
        .unwrap();
    assert!(authorize_response.status().is_redirection());
    let authorize_url = authorize_response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .expect("OAuth authorize response should include a location")
        .to_string();
    let state = url::Url::parse(&authorize_url)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned())
        })
        .expect("OAuth authorize URL should include a state");
    let code = format!("mock-gh-code-{state}");
    let callback_url = format!(
        "{}/api/auth/callback?code={}&state={}",
        BASE_URL,
        urlencoding::encode(&code),
        urlencoding::encode(&state)
    );
    client.get(callback_url).send().await.unwrap()
}

/// Decode the payload of a JWT without verifying the signature (tests only).
pub fn decode_jwt_payload(token: &str) -> Value {
    use base64::Engine;
    let payload_segment = token.split('.').nth(1).expect("JWT payload segment");
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload_segment)
        .expect("JWT payload should be valid base64url");
    serde_json::from_slice(&bytes).expect("JWT payload should be valid JSON")
}

/// Seed a verified org domain row directly into D1, bypassing DNS.
/// Uses unique ids derived from the domain.
pub fn seed_verified_org_domain(org_id: &str, domain: &str) -> bool {
    let id = format!("seed-{}", domain.replace('.', "-"));
    d1_execute(&format!(
        "INSERT INTO org_domains (id, org_id, domain, verification_method, verification_token, is_verified, created_at, verified_at)          VALUES ('{id}', '{org_id}', '{domain}', 'dns', 'seedtoken', 1, 1, 1)"
    ))
}

/// Seed a "corporate" organization directly in D1 for JIT tests: a dedicated
/// billing account at the given tier, the org linked to it, and the test admin
/// user ("1000") as owner member. Returns the org id, or `None` if wrangler is
/// unavailable.
///
/// Seeding in SQL (rather than POST /api/orgs) avoids the create-org endpoint's
/// side effect of re-pointing the caller's shared session to the new org.
pub fn seed_corp_org(suffix: &str, tier: &str) -> Option<String> {
    let org_id = format!("jitorg-{suffix}");
    let ba_id = format!("jitba-{suffix}");
    let admin_id = get_test_user_id();
    let ok = d1_execute(&format!(
        "INSERT INTO billing_accounts (id, owner_user_id, tier, created_at)          VALUES ('{ba_id}', '{admin_id}', '{tier}', 1);          INSERT INTO organizations (id, name, slug, created_at, created_by, billing_account_id)          VALUES ('{org_id}', 'JIT Corp {suffix}', 'jitorg-{suffix}', 1, '{admin_id}', '{ba_id}');          INSERT INTO org_members (org_id, user_id, role, joined_at)          VALUES ('{org_id}', '{admin_id}', 'owner', 1)"
    ));
    ok.then_some(org_id)
}

/// Count membership rows for a user in an org directly in D1.
pub fn count_membership(org_id: &str, user_id: &str) -> i64 {
    d1_query(&format!(
        "SELECT COUNT(*) as count FROM org_members WHERE org_id = '{org_id}' AND user_id = '{user_id}'"
    ))
    .and_then(|rows| rows.first()?["count"].as_i64())
    .unwrap_or(-1)
}

/// Look up a user id by email in D1.
pub fn get_user_id_by_email(email: &str) -> Option<String> {
    d1_query(&format!("SELECT id FROM users WHERE email = '{email}'"))
        .and_then(|rows| rows.first()?["id"].as_str().map(str::to_string))
}

/// Get a member's role in an org directly from D1.
pub fn get_member_role(org_id: &str, user_id: &str) -> Option<String> {
    d1_query(&format!(
        "SELECT role FROM org_members WHERE org_id = '{org_id}' AND user_id = '{user_id}'"
    ))
    .and_then(|rows| rows.first()?["role"].as_str().map(str::to_string))
}
