use reqwest::StatusCode;
use serde_json::json;

mod common;
use common::*;

async fn get_dynamic_hosts_setting(client: &reqwest::Client) -> String {
    let response = client
        .get(format!("{}/api/admin/settings", BASE_URL))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let settings: serde_json::Value = response.json().await.unwrap();
    settings["template_dynamic_hosts_enabled"]
        .as_str()
        .unwrap_or("false")
        .to_string()
}

async fn set_dynamic_hosts_setting(client: &reqwest::Client, value: &str) -> StatusCode {
    client
        .put(format!("{}/api/admin/settings", BASE_URL))
        .json(&json!({
            "key": "template_dynamic_hosts_enabled",
            "value": value
        }))
        .send()
        .await
        .unwrap()
        .status()
}

async fn create_template_link(
    client: &reqwest::Client,
    destination_url: &str,
    extra_fields: serde_json::Value,
) -> (StatusCode, String) {
    let mut body = json!({
        "destination_url": destination_url,
        "is_template": true,
        "redirect_type": "307"
    });
    if let (Some(body_object), Some(extra_object)) =
        (body.as_object_mut(), extra_fields.as_object())
    {
        for (key, value) in extra_object {
            body_object.insert(key.clone(), value.clone());
        }
    }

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

#[tokio::test]
async fn test_dynamic_host_creation_policy_and_toggle() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_setting = get_dynamic_hosts_setting(&auth_client).await;

    assert_eq!(
        set_dynamic_hosts_setting(&auth_client, "false").await,
        StatusCode::OK
    );

    let (rejected_status, rejected_body) = create_template_link(
        &auth_client,
        "https://{{ request.query.host }}/landing",
        json!({}),
    )
    .await;
    let (fixed_status, _fixed_body) = create_template_link(
        &auth_client,
        "https://fixed.example.com/search?q={{ request.query.q | urlencode }}",
        json!({}),
    )
    .await;
    let (static_template_status, _static_template_body) = create_template_link(
        &auth_client,
        "https://static-template.example.com",
        json!({}),
    )
    .await;

    assert_eq!(
        set_dynamic_hosts_setting(&auth_client, "true").await,
        StatusCode::OK
    );
    let (enabled_status, enabled_body) = create_template_link(
        &auth_client,
        "https://{{ request.query.host }}/landing",
        json!({}),
    )
    .await;

    let (enabled_redirect_status, enabled_redirect_location) = if enabled_status == StatusCode::OK {
        let enabled_link: serde_json::Value = serde_json::from_str(&enabled_body).unwrap();
        let short_code = enabled_link["short_code"].as_str().unwrap();
        let response = public_client
            .get(format!(
                "{}/{}?host={}",
                BASE_URL,
                short_code,
                urlencoding::encode("dynamic.example.com")
            ))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        (status, location)
    } else {
        (StatusCode::INTERNAL_SERVER_ERROR, String::new())
    };

    set_dynamic_hosts_setting(&auth_client, &original_setting).await;

    assert_eq!(rejected_status, StatusCode::BAD_REQUEST);
    let rejected_text = rejected_body;
    assert!(
        rejected_text.contains("fixed absolute HTTP or HTTPS origin")
            || rejected_text.contains("dynamic template hosts are disabled"),
        "unexpected rejection body: {rejected_text}"
    );
    assert_eq!(fixed_status, StatusCode::OK);
    assert_eq!(static_template_status, StatusCode::OK);
    assert_eq!(enabled_status, StatusCode::OK);
    assert_eq!(enabled_redirect_status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        enabled_redirect_location,
        "https://dynamic.example.com/landing"
    );
}

#[tokio::test]
async fn test_disabling_dynamic_hosts_makes_existing_dynamic_template_fail_closed() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_setting = get_dynamic_hosts_setting(&auth_client).await;

    assert_eq!(
        set_dynamic_hosts_setting(&auth_client, "true").await,
        StatusCode::OK
    );
    let (create_status, link) =
        create_template_link(&auth_client, "{{ request.query.target }}", json!({})).await;

    let mut disabled_status = StatusCode::INTERNAL_SERVER_ERROR;
    let mut disabled_location = String::new();
    let mut click_count = -1;
    if create_status == StatusCode::OK {
        let link: serde_json::Value = serde_json::from_str(&link).unwrap();
        let short_code = link["short_code"].as_str().unwrap().to_string();
        let link_id = link["id"].as_str().unwrap().to_string();

        assert_eq!(
            set_dynamic_hosts_setting(&auth_client, "false").await,
            StatusCode::OK
        );
        let response = public_client
            .get(format!(
                "{}/{}?target={}",
                BASE_URL,
                short_code,
                urlencoding::encode("https://scanner-evasion.example/landing")
            ))
            .send()
            .await
            .unwrap();
        disabled_status = response.status();
        disabled_location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();

        let persisted: serde_json::Value = auth_client
            .get(format!("{}/api/links/{}", BASE_URL, link_id))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        click_count = persisted["click_count"].as_i64().unwrap_or(-1);
    }

    set_dynamic_hosts_setting(&auth_client, &original_setting).await;

    assert_eq!(create_status, StatusCode::OK);
    assert_eq!(disabled_status, StatusCode::FOUND);
    assert!(
        disabled_location.ends_with("/404"),
        "expected fail-close redirect, got {disabled_location}"
    );
    assert_eq!(click_count, 0);
}

#[tokio::test]
async fn test_fixed_host_templates_continue_working_across_toggle() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_setting = get_dynamic_hosts_setting(&auth_client).await;

    assert_eq!(
        set_dynamic_hosts_setting(&auth_client, "false").await,
        StatusCode::OK
    );
    let template = "https://fixed-toggle.example.com/search?q={{ request.query.q | urlencode }}";
    let (create_status, link) = create_template_link(&auth_client, template, json!({})).await;

    let mut disabled_result = (StatusCode::INTERNAL_SERVER_ERROR, String::new());
    let mut enabled_result = (StatusCode::INTERNAL_SERVER_ERROR, String::new());
    let mut redisabled_result = (StatusCode::INTERNAL_SERVER_ERROR, String::new());
    if create_status == StatusCode::OK {
        let link: serde_json::Value = serde_json::from_str(&link).unwrap();
        let short_code = link["short_code"].as_str().unwrap();
        let url = format!(
            "{}/{}?q={}",
            BASE_URL,
            short_code,
            urlencoding::encode("hello world")
        );

        let response = public_client.get(&url).send().await.unwrap();
        disabled_result = (
            response.status(),
            response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );

        assert_eq!(
            set_dynamic_hosts_setting(&auth_client, "true").await,
            StatusCode::OK
        );
        let response = public_client.get(&url).send().await.unwrap();
        enabled_result = (
            response.status(),
            response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );

        assert_eq!(
            set_dynamic_hosts_setting(&auth_client, "false").await,
            StatusCode::OK
        );
        let response = public_client.get(&url).send().await.unwrap();
        redisabled_result = (
            response.status(),
            response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );
    }

    set_dynamic_hosts_setting(&auth_client, &original_setting).await;

    assert_eq!(create_status, StatusCode::OK);
    for (status, location) in [disabled_result, enabled_result, redisabled_result] {
        assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(
            location,
            "https://fixed-toggle.example.com/search?q=hello%20world"
        );
    }
}

#[tokio::test]
async fn test_device_specific_template_origins_validate_independently() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_setting = get_dynamic_hosts_setting(&auth_client).await;
    assert_eq!(
        set_dynamic_hosts_setting(&auth_client, "false").await,
        StatusCode::OK
    );

    let (dynamic_ios_status, dynamic_ios_body) = create_template_link(
        &auth_client,
        "https://main-policy.example.com/default",
        json!({ "ios_url": "https://{{ request.query.host }}/ios" }),
    )
    .await;

    let fixed_ios = "https://ios-policy.example.com/app/{{ request.query.q | urlencode }}";
    let (fixed_status, fixed_link) = create_template_link(
        &auth_client,
        "https://main-policy.example.com/default",
        json!({ "ios_url": fixed_ios }),
    )
    .await;

    let mut ios_redirect = (StatusCode::INTERNAL_SERVER_ERROR, String::new());
    let mut update_dynamic_status = StatusCode::INTERNAL_SERVER_ERROR;
    if fixed_status == StatusCode::OK {
        let fixed_link: serde_json::Value = serde_json::from_str(&fixed_link).unwrap();
        let link_id = fixed_link["id"].as_str().unwrap();
        let short_code = fixed_link["short_code"].as_str().unwrap();
        let response = public_client
            .get(format!("{}/{}?q=abc", BASE_URL, short_code))
            .header(
                "user-agent",
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)",
            )
            .send()
            .await
            .unwrap();
        ios_redirect = (
            response.status(),
            response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );

        update_dynamic_status = auth_client
            .put(format!("{}/api/links/{}", BASE_URL, link_id))
            .json(&json!({
                "ios_url": "https://{{ request.query.host }}/ios"
            }))
            .send()
            .await
            .unwrap()
            .status();
    }

    set_dynamic_hosts_setting(&auth_client, &original_setting).await;

    assert_eq!(dynamic_ios_status, StatusCode::BAD_REQUEST);
    assert!(
        dynamic_ios_body.contains("fixed absolute HTTP or HTTPS origin"),
        "unexpected device rejection body: {dynamic_ios_body}"
    );
    assert_eq!(fixed_status, StatusCode::OK);
    assert_eq!(ios_redirect.0, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(ios_redirect.1, "https://ios-policy.example.com/app/abc");
    assert_eq!(update_dynamic_status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_dynamic_host_setting_validation_and_public_exposure() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_setting = get_dynamic_hosts_setting(&auth_client).await;

    let invalid_status = auth_client
        .put(format!("{}/api/admin/settings", BASE_URL))
        .json(&json!({
            "key": "template_dynamic_hosts_enabled",
            "value": "maybe"
        }))
        .send()
        .await
        .unwrap()
        .status();

    assert_eq!(
        set_dynamic_hosts_setting(&auth_client, "true").await,
        StatusCode::OK
    );
    let enabled_public: serde_json::Value = public_client
        .get(format!("{}/api/settings", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let enabled_value = enabled_public["template_dynamic_hosts_enabled"].as_bool();

    assert_eq!(
        set_dynamic_hosts_setting(&auth_client, "false").await,
        StatusCode::OK
    );
    let disabled_public: serde_json::Value = public_client
        .get(format!("{}/api/settings", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let disabled_value = disabled_public["template_dynamic_hosts_enabled"].as_bool();

    set_dynamic_hosts_setting(&auth_client, &original_setting).await;

    assert_eq!(invalid_status, StatusCode::BAD_REQUEST);
    assert_eq!(enabled_value, Some(true));
    assert_eq!(disabled_value, Some(false));
}
