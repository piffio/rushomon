use reqwest::StatusCode;
use serde_json::{Value, json};

mod common;
use common::*;

async fn get_billing_account_id(client: &reqwest::Client) -> String {
    let response = client
        .get(format!("{}/api/billing/status", BASE_URL))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    body["billing_account_id"]
        .as_str()
        .expect("billing account id should be present")
        .to_string()
}

async fn set_billing_tier(admin_client: &reqwest::Client, billing_account_id: &str, tier: &str) {
    let response = admin_client
        .put(format!(
            "{}/api/admin/billing-accounts/{}/tier",
            BASE_URL, billing_account_id
        ))
        .json(&json!({ "tier": tier }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

async fn create_link(client: &reqwest::Client, body: Value) -> (StatusCode, String) {
    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body = response.text().await.unwrap();
    (status, body)
}

async fn get_click_count(client: &reqwest::Client, link_id: &str) -> i64 {
    let response = client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let link: Value = response.json().await.unwrap();
    link["click_count"].as_i64().unwrap_or(0)
}

async fn wait_for_click_count(client: &reqwest::Client, link_id: &str, expected: i64) {
    for _ in 0..20 {
        if get_click_count(client, link_id).await == expected {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(get_click_count(client, link_id).await, expected);
}

fn fixed_template_body() -> Value {
    json!({
        "destination_url": "https://template-tier.example.com/landing?q={{ request.query.q | urlencode }}",
        "is_template": true,
        "redirect_type": "307"
    })
}

#[tokio::test]
async fn test_free_tier_cannot_create_or_convert_template_links() {
    let admin_client = authenticated_client();
    let user_client = create_mock_oauth_user_client().await;
    let billing_account_id = get_billing_account_id(&user_client).await;
    set_billing_tier(&admin_client, &billing_account_id, "free").await;

    let (create_status, create_body) = create_link(&user_client, fixed_template_body()).await;
    assert_eq!(create_status, StatusCode::FORBIDDEN);
    assert!(create_body.contains("Template links require a Pro plan or above"));

    let (static_status, static_body) = create_link(
        &user_client,
        json!({
            "destination_url": "https://example.com/static-before-template-conversion",
            "redirect_type": "301"
        }),
    )
    .await;
    assert_eq!(static_status, StatusCode::OK);
    let static_link: Value = serde_json::from_str(&static_body).unwrap();
    let static_link_id = static_link["id"].as_str().unwrap();

    let convert_response = user_client
        .put(format!("{}/api/links/{}", BASE_URL, static_link_id))
        .json(&json!({
            "destination_url": "https://template-tier.example.com/converted?q={{ request.query.q | urlencode }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(convert_response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_existing_template_runtime_follows_current_tier() {
    let admin_client = authenticated_client();
    let user_client = create_mock_oauth_user_client().await;
    let public_client = test_client();
    let billing_account_id = get_billing_account_id(&user_client).await;

    set_billing_tier(&admin_client, &billing_account_id, "pro").await;
    let (template_status, template_body) = create_link(&user_client, fixed_template_body()).await;
    assert_eq!(template_status, StatusCode::OK);
    let template_link: Value = serde_json::from_str(&template_body).unwrap();
    let template_link_id = template_link["id"].as_str().unwrap();
    let template_short_code = template_link["short_code"].as_str().unwrap();

    let initial_redirect = public_client
        .get(format!("{}/{}?q=before", BASE_URL, template_short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(initial_redirect.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        initial_redirect
            .headers()
            .get(reqwest::header::LOCATION)
            .unwrap(),
        "https://template-tier.example.com/landing?q=before"
    );
    wait_for_click_count(&user_client, template_link_id, 1).await;

    set_billing_tier(&admin_client, &billing_account_id, "free").await;
    let (static_status, static_body) = create_link(
        &user_client,
        json!({
            "destination_url": "https://example.com/static-remains-active",
            "redirect_type": "301"
        }),
    )
    .await;
    assert_eq!(static_status, StatusCode::OK);
    let static_link: Value = serde_json::from_str(&static_body).unwrap();
    let static_short_code = static_link["short_code"].as_str().unwrap();

    let blocked_redirect = public_client
        .get(format!("{}/{}?q=blocked", BASE_URL, template_short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_redirect.status(), StatusCode::FOUND);
    let blocked_location = blocked_redirect
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert!(blocked_location.ends_with("/404"));
    assert_eq!(get_click_count(&user_client, template_link_id).await, 1);

    let static_redirect = public_client
        .get(format!("{}/{}", BASE_URL, static_short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(static_redirect.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        static_redirect
            .headers()
            .get(reqwest::header::LOCATION)
            .unwrap(),
        "https://example.com/static-remains-active"
    );

    set_billing_tier(&admin_client, &billing_account_id, "pro").await;
    let reupgraded_redirect = public_client
        .get(format!("{}/{}?q=after", BASE_URL, template_short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(reupgraded_redirect.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        reupgraded_redirect
            .headers()
            .get(reqwest::header::LOCATION)
            .unwrap(),
        "https://template-tier.example.com/landing?q=after"
    );

    set_billing_tier(&admin_client, &billing_account_id, "free").await;
}
