use reqwest::StatusCode;
use serde_json::json;

mod common;
use common::*;

async fn get_template_dynamic_hosts_setting(client: &reqwest::Client) -> String {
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

async fn set_template_dynamic_hosts_setting(client: &reqwest::Client, value: &str) {
    let response = client
        .put(format!("{}/api/admin/settings", BASE_URL))
        .json(&json!({
            "key": "template_dynamic_hosts_enabled",
            "value": value
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

async fn add_blacklist_entry(client: &reqwest::Client, destination: &str, match_type: &str) {
    let response = client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&json!({
            "destination": destination,
            "match_type": match_type,
            "reason": "Template final-url blacklist integration test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

async fn remove_blacklist_entries(client: &reqwest::Client, destination: &str, match_type: &str) {
    let entries: serde_json::Value = client
        .get(format!("{}/api/admin/blacklist", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    if let Some(entries) = entries.as_array() {
        for entry in entries {
            if entry["destination"].as_str() == Some(destination)
                && entry["match_type"].as_str() == Some(match_type)
            {
                let response = client
                    .delete(format!(
                        "{}/api/admin/blacklist/{}",
                        BASE_URL,
                        entry["id"].as_str().unwrap()
                    ))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
            }
        }
    }
}

#[tokio::test]
async fn test_redirect_with_301() {
    let short_code = create_link_and_get_code("https://example.com/destination").await;
    let client = test_client(); // Doesn't follow redirects

    let response = client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY); // 301
    assert_eq!(
        response.headers().get("location").unwrap(),
        "https://example.com/destination"
    );
}

#[tokio::test]
async fn test_nonexistent_short_code_redirects_to_404_page() {
    let client = test_client();

    let response = client
        .get(format!("{}/nonexistent999", BASE_URL))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FOUND); // 302
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        location.ends_with("/404"),
        "Expected redirect to /404, got: {}",
        location
    );
}

#[tokio::test]
async fn test_redirect_increments_click_count() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create link (authenticated)
    let create_response = create_test_link("https://example.com", None).await;
    let link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Initial click count should be 0
    assert_eq!(link["click_count"], 0);

    // Access the short link (public, unauthenticated)
    let redirect_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    // Verify we got the redirect
    assert_eq!(
        redirect_response.status(),
        reqwest::StatusCode::MOVED_PERMANENTLY
    );

    // Get link and check click count (authenticated)
    let get_response = auth_client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();

    let updated_link: serde_json::Value = get_response.json().await.unwrap();
    let click_count = updated_link["click_count"].as_i64().unwrap_or(0);

    assert_eq!(
        click_count, 1,
        "Click count should be 1 after redirect, got {}",
        click_count
    );
}

#[tokio::test]
async fn test_disabled_link_redirects_to_404_page() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create a link
    let create_response = create_test_link("https://example.com", None).await;
    let link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Verify link works initially and check initial click count
    let initial_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(
        initial_response.status(),
        reqwest::StatusCode::MOVED_PERMANENTLY
    );
    assert_eq!(
        initial_response.headers().get("location").unwrap(),
        "https://example.com/"
    );

    // Check click count after initial access
    let initial_count_response = auth_client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();
    let initial_link: serde_json::Value = initial_count_response.json().await.unwrap();
    let initial_click_count = initial_link["click_count"].as_i64().unwrap_or(0);

    // Disable the link using regular user endpoint
    let disable_response = auth_client
        .put(format!("{}/api/links/{}", BASE_URL, link_id))
        .json(&serde_json::json!({"status": "disabled"}))
        .send()
        .await
        .unwrap();

    assert_eq!(disable_response.status(), StatusCode::OK);

    // Try to access the disabled link (public)
    let response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    // Should redirect to 404
    assert_eq!(response.status(), StatusCode::FOUND); // 302 redirect to 404
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        location.ends_with("/404"),
        "Expected redirect to /404 for disabled link, got: {}",
        location
    );

    // Verify click count didn't increment beyond initial access
    let get_response = auth_client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();

    let updated_link: serde_json::Value = get_response.json().await.unwrap();
    let final_click_count = updated_link["click_count"].as_i64().unwrap_or(0);
    assert_eq!(
        final_click_count, initial_click_count,
        "Click count should remain {} for disabled link, got {}",
        initial_click_count, final_click_count
    );

    // Clean up - restore original status
    let restore_response = auth_client
        .put(format!("{}/api/links/{}", BASE_URL, link_id))
        .json(&serde_json::json!({"status": "active"}))
        .send()
        .await
        .unwrap();
    assert_eq!(restore_response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_inactive_link_redirects_to_404_page() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create and then delete (soft delete) a link
    let create_response = create_test_link("https://example.com", None).await;
    let link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Delete the link (soft delete, authenticated)
    let _ = auth_client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();

    // Try to access the short link (public)
    let response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FOUND); // 302
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        location.ends_with("/404"),
        "Expected redirect to /404, got: {}",
        location
    );
}

#[tokio::test]
async fn test_root_redirects_to_frontend() {
    let client = test_client();

    let response = client.get(format!("{}/", BASE_URL)).send().await.unwrap();

    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY); // 301
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        !location.is_empty(),
        "Expected Location header to contain frontend URL"
    );
}

#[tokio::test]
async fn test_admin_update_link_status_updates_kv() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create a link
    let create_response = create_test_link("https://example.com", None).await;
    let link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Verify link works initially
    let initial_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(
        initial_response.status(),
        reqwest::StatusCode::MOVED_PERMANENTLY
    );

    // Disable the link using admin endpoint
    let disable_response = auth_client
        .put(format!("{}/api/admin/links/{}", BASE_URL, link_id))
        .json(&serde_json::json!({"status": "disabled"}))
        .send()
        .await
        .unwrap();

    assert_eq!(disable_response.status(), StatusCode::OK);

    // Try to access the disabled link (public)
    let response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    // Should redirect to 404
    assert_eq!(response.status(), StatusCode::FOUND); // 302 redirect to 404
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        location.ends_with("/404"),
        "Expected redirect to /404 for disabled link, got: {}",
        location
    );

    // Clean up - restore original status
    let restore_response = auth_client
        .put(format!("{}/api/admin/links/{}", BASE_URL, link_id))
        .json(&serde_json::json!({"status": "active"}))
        .send()
        .await
        .unwrap();
    assert_eq!(restore_response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_admin_reactivate_blocked_link_restores_redirect() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    let create_response = create_test_link("https://example.com/reactivate", None).await;
    let link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    let block_response = auth_client
        .put(format!("{}/api/admin/links/{}", BASE_URL, link_id))
        .json(&serde_json::json!({"status": "blocked"}))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);

    let blocked_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_response.status(), StatusCode::FOUND);
    let blocked_location = blocked_response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        blocked_location.ends_with("/404"),
        "Expected blocked link to redirect to /404, got: {}",
        blocked_location
    );

    let reactivate_response = auth_client
        .put(format!("{}/api/admin/links/{}", BASE_URL, link_id))
        .json(&serde_json::json!({"status": "active"}))
        .send()
        .await
        .unwrap();
    assert_eq!(reactivate_response.status(), StatusCode::OK);

    let restored_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(restored_response.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        restored_response.headers().get("location").unwrap(),
        "https://example.com/reactivate"
    );
}

#[tokio::test]
async fn test_blacklist_block_retroactively_disables_normalized_exact_match_link() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let unique_domain = format!("retroactive-{}.example.net", unique_short_code("blk"));
    let normalized_destination = format!("http://{}/", unique_domain);
    let blacklist_destination = format!("http://{}", unique_domain);

    let create_response = create_test_link(&normalized_destination, None).await;
    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    let initial_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(initial_response.status(), StatusCode::MOVED_PERMANENTLY);

    let blacklist_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": blacklist_destination,
            "match_type": "exact",
            "reason": "Retroactive normalization test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(blacklist_response.status(), StatusCode::OK);

    let blocked_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_response.status(), StatusCode::FOUND);
    let blocked_location = blocked_response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        blocked_location.ends_with("/404"),
        "Expected blacklisted link to redirect to /404, got: {}",
        blocked_location
    );

    let blacklist_entries: serde_json::Value = auth_client
        .get(format!("{}/api/admin/blacklist", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    if let Some(entries) = blacklist_entries.as_array() {
        for entry in entries {
            if entry["destination"].as_str() == Some(normalized_destination.as_str()) {
                let delete_response = auth_client
                    .delete(format!(
                        "{}/api/admin/blacklist/{}",
                        BASE_URL,
                        entry["id"].as_str().unwrap()
                    ))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(delete_response.status(), StatusCode::OK);
            }
        }
    }
}

#[tokio::test]
async fn test_domain_block_removes_kv_and_redirects_to_404() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let unique_domain = format!("domain-block-{}.example.net", unique_short_code("dom"));
    let destination_url = format!("https://{}/landing", unique_domain);

    let create_response = create_test_link(&destination_url, None).await;
    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    let initial_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(initial_response.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        initial_response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        destination_url
    );

    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": unique_domain,
            "match_type": "domain",
            "reason": "Domain blocking regression test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);

    let blocked_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_response.status(), StatusCode::FOUND);
    let blocked_location = blocked_response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        blocked_location.ends_with("/404"),
        "Expected blocked link to redirect to /404, got: {}",
        blocked_location
    );

    let blacklist_entries: serde_json::Value = auth_client
        .get(format!("{}/api/admin/blacklist", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    if let Some(entries) = blacklist_entries.as_array() {
        for entry in entries {
            if entry["destination"].as_str() == Some(unique_domain.as_str())
                && entry["match_type"].as_str() == Some("domain")
            {
                let delete_response = auth_client
                    .delete(format!(
                        "{}/api/admin/blacklist/{}",
                        BASE_URL,
                        entry["id"].as_str().unwrap()
                    ))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(delete_response.status(), StatusCode::OK);
            }
        }
    }
}

#[tokio::test]
async fn test_redirect_appends_utm_params() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create link with UTM params
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/page",
            "utm_params": {
                "utm_source": "newsletter",
                "utm_medium": "email",
                "utm_campaign": "spring_sale"
            }
        }))
        .send()
        .await
        .unwrap();

    let status = create_response.status();
    if status == StatusCode::FORBIDDEN {
        println!("User not on Pro tier, skipping UTM test");
        return;
    }
    assert_eq!(status, StatusCode::OK);

    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Follow the redirect and check Location header
    let response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);

    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();

    assert!(
        location.contains("utm_source=newsletter"),
        "Expected utm_source in redirect URL, got: {}",
        location
    );
    assert!(
        location.contains("utm_medium=email"),
        "Expected utm_medium in redirect URL, got: {}",
        location
    );
    assert!(
        location.contains("utm_campaign=spring_sale"),
        "Expected utm_campaign in redirect URL, got: {}",
        location
    );
    assert!(
        location.starts_with("https://example.com/page"),
        "Expected destination base URL, got: {}",
        location
    );

    // Clean up
    let link_id = link["id"].as_str().unwrap();
    let _ = auth_client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
}

#[tokio::test]
async fn test_redirect_forwards_visitor_query_params() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create link with forward_query_params enabled
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/landing",
            "forward_query_params": true
        }))
        .send()
        .await
        .unwrap();

    let status = create_response.status();
    if status == StatusCode::FORBIDDEN {
        println!("User not on Pro tier, skipping forwarding test");
        return;
    }
    assert_eq!(status, StatusCode::OK);

    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Access short link with visitor query params
    let response = public_client
        .get(format!(
            "{}/{}?ref=twitter&campaign=launch",
            BASE_URL, short_code
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);

    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();

    assert!(
        location.contains("ref=twitter"),
        "Expected ref param forwarded, got: {}",
        location
    );
    assert!(
        location.contains("campaign=launch"),
        "Expected campaign param forwarded, got: {}",
        location
    );
    assert!(
        location.starts_with("https://example.com/landing"),
        "Expected destination base URL, got: {}",
        location
    );

    // Clean up
    let link_id = link["id"].as_str().unwrap();
    let _ = auth_client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
}

#[tokio::test]
async fn test_redirect_visitor_params_override_utm() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create link with both UTM params and forwarding enabled
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/page",
            "utm_params": {
                "utm_source": "newsletter",
                "utm_medium": "email"
            },
            "forward_query_params": true
        }))
        .send()
        .await
        .unwrap();

    let status = create_response.status();
    if status == StatusCode::FORBIDDEN {
        println!("User not on Pro tier, skipping UTM override test");
        return;
    }
    assert_eq!(status, StatusCode::OK);

    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Visitor provides utm_source — should override the static value
    let response = public_client
        .get(format!("{}/{}?utm_source=twitter", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);

    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();

    // Visitor's utm_source=twitter should win over static newsletter
    assert!(
        location.contains("utm_source=twitter"),
        "Expected visitor utm_source to override static, got: {}",
        location
    );
    // Static utm_medium should still be present (no conflict)
    assert!(
        location.contains("utm_medium=email"),
        "Expected static utm_medium to be present, got: {}",
        location
    );

    // Clean up
    let link_id = link["id"].as_str().unwrap();
    let _ = auth_client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
}

#[tokio::test]
async fn test_redirect_no_forwarding_strips_visitor_params() {
    let auth_client = authenticated_client();
    let public_client = test_client();

    // Create link WITHOUT forward_query_params
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/clean",
            "forward_query_params": false
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(create_response.status(), StatusCode::OK);

    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    // Access short link with visitor query params
    let response = public_client
        .get(format!(
            "{}/{}?ref=should_not_forward",
            BASE_URL, short_code
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);

    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();

    assert!(
        !location.contains("ref=should_not_forward"),
        "Visitor params should NOT be forwarded when disabled, got: {}",
        location
    );

    // Clean up
    let link_id = link["id"].as_str().unwrap();
    let _ = auth_client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
}

#[tokio::test]
async fn test_mailto_redirect_serves_interstitial() {
    let short_code =
        create_link_and_get_code("mailto:hello@example.com?subject=Hello%20there").await;
    let client = test_client();

    let response = client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    // mailto destinations are served as a 200 HTML interstitial, not a 30x
    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        content_type.starts_with("text/html"),
        "Expected text/html, got: {}",
        content_type
    );

    let body = response.text().await.unwrap();
    assert!(body.contains("setTimeout(function () {"));
    assert!(body.contains("}, 3000);"));
    assert_eq!(body.matches("window.location.href").count(), 1);
    assert!(body.contains("content=\"4;url="));
    assert!(!body.contains("content=\"0;url="));
    assert!(body.contains("<noscript>"));
    assert!(body.contains("Open Email App"));
    assert!(body.contains("Your email app will open in a few seconds"));
    assert!(
        body.contains("hello@example.com"),
        "Interstitial must show the recipient address"
    );
}

#[tokio::test]
async fn test_mailto_redirect_increments_click_count() {
    let response = create_test_link("mailto:clicks@example.com", None).await;
    let link: serde_json::Value = response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap().to_string();
    let link_id = link["id"].as_str().unwrap().to_string();

    let client = test_client();
    let _ = client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    // Click logging is deferred via waitUntil; give it a moment
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;

    let auth_client = authenticated_client();
    let get_response = auth_client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();
    let fetched: serde_json::Value = get_response.json().await.unwrap();
    assert_eq!(fetched["click_count"], 1);
}

#[tokio::test]
async fn test_mailto_interstitial_displays_path_and_to_recipients() {
    let short_code =
        create_link_and_get_code("mailto:path@example.com?to=query@example.com&subject=Hello")
            .await;
    let client = test_client();

    let response = client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.text().await.unwrap();
    assert!(
        body.contains("path@example.com, query@example.com"),
        "Interstitial must display the complete To recipient list"
    );
}

#[tokio::test]
async fn test_template_link_renders_request_context_end_to_end() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/search?q={{ request.query.q | urlencode }}&lang={{ request.headers['accept-language'] | urlencode }}&secret={{ request.headers.authorization }}{{ request.headers.cookie }}{{ request.headers['cf-connecting-ip'] }}{{ request.headers['true-client-ip'] }}{{ request.headers['cf-access-jwt-assertion'] }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();
    assert_eq!(link["is_template"], true);
    assert_eq!(link["redirect_type"], "307");

    let export = auth_client
        .get(format!("{}/api/links/export", BASE_URL))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(export.starts_with("short_code,destination_url,is_template,"));
    assert!(export.contains(",true,"));

    let import_response = auth_client
        .post(format!("{}/api/links/import", BASE_URL))
        .json(&json!({
            "links": [{
                "destination_url": link["destination_url"],
                "is_template": true
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(import_response.status(), StatusCode::OK);
    let import_result: serde_json::Value = import_response.json().await.unwrap();
    assert_eq!(import_result["created"], 0);
    assert_eq!(import_result["failed"], 1);

    let response = public_client
        .get(format!(
            "{}/{}?q=hello%20world",
            BASE_URL,
            link["short_code"].as_str().unwrap()
        ))
        .header("accept-language", "en-CA")
        .header("authorization", "Bearer must-not-leak")
        .header("cookie", "session=must-not-leak")
        .header("true-client-ip", "192.0.2.1")
        .header("cf-access-jwt-assertion", "must-not-leak")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response.headers().get("cache-control").unwrap(),
        "private, no-store"
    );
    assert_eq!(
        response.headers().get("location").unwrap(),
        "https://example.com/search?q=hello%20world&lang=en-CA&secret="
    );

    let missing_value_response = public_client
        .get(format!(
            "{}/{}",
            BASE_URL,
            link["short_code"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(
        missing_value_response.status(),
        StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(
        missing_value_response.headers().get("location").unwrap(),
        "https://example.com/search?q=&lang=&secret="
    );

    let update_response = auth_client
        .put(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .json(&json!({
            "destination_url": "https://example.com/static",
            "is_template": false,
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_response.status(), StatusCode::OK);

    let static_response = public_client
        .get(format!(
            "{}/{}",
            BASE_URL,
            link["short_code"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(static_response.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        static_response.headers().get("location").unwrap(),
        "https://example.com/static"
    );
}

#[tokio::test]
async fn test_template_utility_functions_end_to_end() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/path{% if randrange(100) < 50 %}-a{% else %}-b{% endif %}?date={{ 0 | dateformat(format='short') }}&bucket={{ randrange(1) }}&now={{ now() | datetimeformat(format='unix') }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();
    let response = public_client
        .get(format!(
            "{}/{}",
            BASE_URL,
            link["short_code"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        location.starts_with("https://example.com/path-a?")
            || location.starts_with("https://example.com/path-b?")
    );
    assert!(location.contains("date=1970-01-01&bucket=0&now="));
    let timestamp = location.rsplit('=').next().unwrap().parse::<i64>().unwrap();
    assert!(timestamp > 0);
}

#[tokio::test]
async fn test_template_link_rejects_invalid_configuration() {
    let client = authenticated_client();

    let permanent_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/{{ request.query.q }}",
            "is_template": true,
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(permanent_response.status(), StatusCode::BAD_REQUEST);

    let invalid_syntax_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/{{ invalid",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid_syntax_response.status(), StatusCode::BAD_REQUEST);

    let unsupported_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/{{ 'x' | nosuchfilter }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(unsupported_response.status(), StatusCode::BAD_REQUEST);
    let unsupported_body = unsupported_response.text().await.unwrap();
    assert!(unsupported_body.contains("unsupported"));

    let composite_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/{{ ['a'] }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(composite_response.status(), StatusCode::BAD_REQUEST);

    let oversized_source = format!("https://example.com/{}", "x".repeat(4097));
    let oversized_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": oversized_source,
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(oversized_response.status(), StatusCode::BAD_REQUEST);

    let unsupported_device_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/{{ request.query.q | urlencode }}",
            "ios_url": "https://example.com/{{ 'x' | nosuchfilter }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        unsupported_device_response.status(),
        StatusCode::BAD_REQUEST
    );

    let create_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/{{ request.query.q | urlencode }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();

    let update_response = client
        .put(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .json(&json!({
            "destination_url": "https://example.com/{{ 'x' | nosuchfilter }}"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_template_redirect_failures_do_not_record_clicks() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_dynamic_hosts_setting = get_template_dynamic_hosts_setting(&auth_client).await;
    set_template_dynamic_hosts_setting(&auth_client, "true").await;
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "{{ request.query.target }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    for target in ["/relative", "javascript:alert(1)"] {
        let response = public_client
            .get(format!(
                "{}/{}?target={}",
                BASE_URL,
                short_code,
                urlencoding::encode(target)
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FOUND);
        assert!(
            response
                .headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap()
                .ends_with("/404")
        );
    }

    let persisted: serde_json::Value = auth_client
        .get(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted["click_count"], 0);
    set_template_dynamic_hosts_setting(&auth_client, &original_dynamic_hosts_setting).await;
}

#[tokio::test]
async fn test_template_resource_limits_do_not_redirect_or_record_clicks() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": format!(
                "https://example.com/{{% for item in '{}' %}}{{% set value = item %}}{{% endfor %}}",
                "x".repeat(3000)
            ),
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();

    let response = public_client
        .get(format!(
            "{}/{}",
            BASE_URL,
            link["short_code"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert!(
        response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("/404")
    );

    let persisted: serde_json::Value = auth_client
        .get(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted["click_count"], 0);
}

#[tokio::test]
async fn test_template_redirect_checks_rendered_domain_blacklist() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_dynamic_hosts_setting = get_template_dynamic_hosts_setting(&auth_client).await;
    set_template_dynamic_hosts_setting(&auth_client, "true").await;
    let blocked_domain = format!("{}.example.net", unique_short_code("template-block"));
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://{{ request.query.host }}/landing",
            "is_template": true,
            "redirect_type": "307",
            "utm_params": {
                "utm_source": "domain-check"
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();

    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&json!({
            "destination": blocked_domain,
            "match_type": "domain",
            "reason": "Template redirect integration test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);

    let response = public_client
        .get(format!(
            "{}/{}?host={}",
            BASE_URL,
            link["short_code"].as_str().unwrap(),
            urlencoding::encode(&blocked_domain)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert!(
        response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("/404")
    );

    let persisted: serde_json::Value = auth_client
        .get(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted["click_count"], 0);

    let blacklist_entries: serde_json::Value = auth_client
        .get(format!("{}/api/admin/blacklist", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    if let Some(entry) = blacklist_entries.as_array().and_then(|entries| {
        entries
            .iter()
            .find(|entry| entry["destination"].as_str() == Some(blocked_domain.as_str()))
    }) {
        let delete_response = auth_client
            .delete(format!(
                "{}/api/admin/blacklist/{}",
                BASE_URL,
                entry["id"].as_str().unwrap()
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(delete_response.status(), StatusCode::OK);
    }
    set_template_dynamic_hosts_setting(&auth_client, &original_dynamic_hosts_setting).await;
}

#[tokio::test]
async fn test_template_exact_blacklist_applies_after_utm_params() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let unique_host = format!("utm-final-{}.example.net", unique_short_code("blk"));
    let template_source = format!("https://{unique_host}/campaign");
    let final_url = format!("{template_source}?utm_source=newsletter");

    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": template_source,
            "is_template": true,
            "redirect_type": "307",
            "utm_params": {
                "utm_source": "newsletter"
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    add_blacklist_entry(&auth_client, &final_url, "exact").await;

    let blocked_response = public_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_response.status(), StatusCode::FOUND);
    assert!(
        blocked_response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("/404")
    );

    let persisted: serde_json::Value = auth_client
        .get(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted["click_count"], 0);

    remove_blacklist_entries(&auth_client, &final_url, "exact").await;
}

#[tokio::test]
async fn test_template_exact_blacklist_applies_after_forwarded_query_params() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let unique_host = format!("forward-final-{}.example.net", unique_short_code("blk"));
    let template_source = format!("https://{unique_host}/landing");
    let bad_final_url = format!("{template_source}?ref=bad");

    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": template_source,
            "is_template": true,
            "redirect_type": "307",
            "forward_query_params": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();
    let short_code = link["short_code"].as_str().unwrap();

    add_blacklist_entry(&auth_client, &bad_final_url, "exact").await;

    let allowed_response = public_client
        .get(format!("{}/{}?ref=other", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed_response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        allowed_response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("{template_source}?ref=other")
    );

    let blocked_response = public_client
        .get(format!("{}/{}?ref=bad", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_response.status(), StatusCode::FOUND);
    assert!(
        blocked_response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("/404")
    );

    remove_blacklist_entries(&auth_client, &bad_final_url, "exact").await;
}

#[tokio::test]
async fn test_device_destination_templates_and_mode_transition_validation() {
    let auth_client = authenticated_client();
    let public_client = test_client();
    let original_dynamic_hosts_setting = get_template_dynamic_hosts_setting(&auth_client).await;
    set_template_dynamic_hosts_setting(&auth_client, "true").await;
    let create_response = auth_client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/default",
            "ios_url": "{{ request.query.ios }}",
            "is_template": true,
            "redirect_type": "307"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();

    let ios_response = public_client
        .get(format!(
            "{}/{}?ios={}",
            BASE_URL,
            link["short_code"].as_str().unwrap(),
            urlencoding::encode("https://apps.example.com/ios")
        ))
        .header(
            "user-agent",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(ios_response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        ios_response.headers().get("location").unwrap(),
        "https://apps.example.com/ios"
    );

    let invalid_transition = auth_client
        .put(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .json(&json!({
            "destination_url": "https://example.com/static",
            "is_template": false,
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid_transition.status(), StatusCode::BAD_REQUEST);
    set_template_dynamic_hosts_setting(&auth_client, &original_dynamic_hosts_setting).await;
}
