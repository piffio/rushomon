use reqwest::StatusCode;
use serde_json::json;

mod common;
use common::*;

use rushomon::utils::short_code::DEFAULT_MIN_RANDOM_CODE_LENGTH;

#[tokio::test]
async fn test_create_link_with_random_short_code() {
    let client = authenticated_client();

    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/test-page",
            "title": "Test Link"
        }))
        .send()
        .await
        .unwrap();

    let status = response.status();
    println!("Response status: {}", status);

    if status.is_server_error() {
        let error_text = response.text().await.unwrap();
        println!("Error response: {}", error_text);
        panic!("Expected 200, got {} with error: {}", status, error_text);
    }

    assert_eq!(status, StatusCode::OK);

    let link: serde_json::Value = response.json().await.unwrap();

    // Verify response structure
    assert!(link["id"].is_string());
    assert!(link["short_code"].is_string());
    assert_eq!(
        link["short_code"].as_str().unwrap().len(),
        DEFAULT_MIN_RANDOM_CODE_LENGTH
    );
    assert_eq!(link["destination_url"], "https://example.com/test-page");
    assert_eq!(link["title"], "Test Link");
    assert_eq!(link["status"], "active");
    assert_eq!(link["click_count"], 0);
}

#[tokio::test]
async fn test_create_link_with_custom_short_code() {
    let client = authenticated_client();

    // Generate unique short code for this test run to avoid collisions
    let custom_code = unique_short_code("gh");

    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://github.com",
            "short_code": custom_code,
            "title": "GitHub"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let link: serde_json::Value = response.json().await.unwrap();
    assert_eq!(link["short_code"], custom_code);
}

#[tokio::test]
async fn test_create_duplicate_short_code_fails() {
    let client = authenticated_client();

    // Generate unique code for this test run
    let unique_code = unique_short_code("dup");

    // Create first link
    let _ = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com",
            "short_code": unique_code
        }))
        .send()
        .await
        .unwrap();

    // Try to create with same short code (should fail)
    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://other.com",
            "short_code": unique_code
        }))
        .send()
        .await
        .unwrap();

    // Should return either 409 Conflict or 500 (current implementation)
    assert!(
        response.status() == StatusCode::CONFLICT || response.status().is_server_error(),
        "Expected 409 or 5xx, got {}",
        response.status()
    );
}

#[tokio::test]
async fn test_list_links() {
    let client = authenticated_client();

    // Create a few test links
    let create_response1 = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/1",
            "title": "Link 1"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response1.status(), StatusCode::OK);

    let create_response2 = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/2",
            "title": "Link 2"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response2.status(), StatusCode::OK);

    // List links
    let response = client
        .get(format!("{}/api/links", BASE_URL))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body: serde_json::Value = response.json().await.unwrap();
    let links = body["data"]
        .as_array()
        .expect("expected data array in paginated response");
    assert!(links.len() >= 2);

    // Verify pagination metadata is present
    assert!(
        body["pagination"].is_object(),
        "expected pagination metadata"
    );
    assert!(body["pagination"]["page"].is_number());
    assert!(body["pagination"]["limit"].is_number());
    assert!(body["pagination"]["total"].is_number());
}

#[tokio::test]
async fn test_get_link_by_id() {
    let client = authenticated_client();

    // Create a link
    let create_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);

    let created_link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = created_link["id"].as_str().unwrap();

    // Get link by ID
    let response = client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let link: serde_json::Value = response.json().await.unwrap();
    assert_eq!(link["id"], link_id);
}

#[tokio::test]
async fn test_delete_link() {
    let client = authenticated_client();

    // Create a link
    let create_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);

    let created_link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = created_link["id"].as_str().unwrap();
    let short_code = created_link["short_code"].as_str().unwrap();

    // Delete link
    let delete_response = client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();

    assert_eq!(delete_response.status(), StatusCode::OK);

    // Verify redirect no longer works (now redirects to /404 page)
    let redirect_client = test_client();
    let redirect_response = redirect_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    assert_eq!(redirect_response.status(), StatusCode::FOUND); // 302
    let location = redirect_response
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
async fn test_delete_link_with_analytics_events() {
    let client = authenticated_client();
    let test_client = test_client(); // Unauthenticated client for redirects

    // Create a link
    let create_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/analytics-test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);

    let created_link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = created_link["id"].as_str().unwrap();
    let short_code = created_link["short_code"].as_str().unwrap();

    // Generate some analytics events by accessing the short URL multiple times
    for i in 0..5 {
        let redirect_response = test_client
            .get(format!("{}/{}", BASE_URL, short_code))
            .header("User-Agent", format!("TestBot/{}", i))
            .header("Referer", format!("https://example.com/referrer{}", i))
            .send()
            .await
            .unwrap();

        // Accept both 301 (moved permanently) and 308 (permanent redirect)
        let status = redirect_response.status();
        assert!(
            status == StatusCode::MOVED_PERMANENTLY || status == StatusCode::from_u16(308).unwrap(),
            "Expected redirect status (301 or 308), got {}",
            status
        );
    }

    // Verify the link has analytics data (click count should be > 0)
    let get_response = client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);

    let link_before_delete: serde_json::Value = get_response.json().await.unwrap();
    let click_count_before = link_before_delete["click_count"].as_i64().unwrap();
    assert!(
        click_count_before >= 5,
        "Expected at least 5 clicks, got {}",
        click_count_before
    );

    // Delete link - this should not fail with FK constraint error
    let delete_response = client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();

    assert_eq!(delete_response.status(), StatusCode::OK);

    // Verify redirect no longer works (now redirects to /404 page)
    let redirect_response = test_client
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();

    assert_eq!(redirect_response.status(), StatusCode::FOUND); // 302
    let location = redirect_response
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

    // Verify link is no longer accessible via API
    let get_after_delete = client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();

    assert_eq!(get_after_delete.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_create_link_with_utm_params() {
    let client = authenticated_client();

    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/utm-test",
            "utm_params": {
                "utm_source": "newsletter",
                "utm_medium": "email",
                "utm_campaign": "spring_sale",
                "utm_term": "running+shoes",
                "utm_content": "banner_top"
            }
        }))
        .send()
        .await
        .unwrap();

    let status = response.status();
    if status == StatusCode::FORBIDDEN {
        println!("User not on Pro tier, skipping UTM create test");
        return;
    }
    assert_eq!(status, StatusCode::OK);

    let link: serde_json::Value = response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();

    // Verify UTM fields are persisted
    assert_eq!(link["utm_params"]["utm_source"], "newsletter");
    assert_eq!(link["utm_params"]["utm_medium"], "email");
    assert_eq!(link["utm_params"]["utm_campaign"], "spring_sale");
    assert_eq!(link["utm_params"]["utm_term"], "running+shoes");
    assert_eq!(link["utm_params"]["utm_content"], "banner_top");

    // Fetch the link and verify UTM is returned
    let get_response = client
        .get(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await
        .unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let fetched: serde_json::Value = get_response.json().await.unwrap();
    assert_eq!(fetched["utm_params"]["utm_source"], "newsletter");

    // Clean up
    let _ = client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
}

#[tokio::test]
async fn test_create_link_with_forward_query_params() {
    let client = authenticated_client();

    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/forward-test",
            "forward_query_params": true
        }))
        .send()
        .await
        .unwrap();

    let status = response.status();
    if status == StatusCode::FORBIDDEN {
        println!("User not on Pro tier, skipping forward_query_params create test");
        return;
    }
    assert_eq!(status, StatusCode::OK);

    let link: serde_json::Value = response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();

    assert_eq!(link["forward_query_params"], true);

    // Clean up
    let _ = client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
}

#[tokio::test]
async fn test_update_link_utm_params() {
    let client = authenticated_client();

    // Create a basic link first
    let create_response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "https://example.com/update-utm-test"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap();

    // Update with UTM params
    let update_response = client
        .put(format!("{}/api/links/{}", BASE_URL, link_id))
        .json(&json!({
            "utm_params": {
                "utm_source": "social",
                "utm_medium": "twitter"
            },
            "forward_query_params": true
        }))
        .send()
        .await
        .unwrap();

    let status = update_response.status();
    if status == StatusCode::FORBIDDEN {
        println!("User not on Pro tier, skipping UTM update test");
        let _ = client
            .delete(format!("{}/api/links/{}", BASE_URL, link_id))
            .send()
            .await;
        return;
    }
    assert_eq!(status, StatusCode::OK);

    let updated: serde_json::Value = update_response.json().await.unwrap();
    assert_eq!(updated["utm_params"]["utm_source"], "social");
    assert_eq!(updated["utm_params"]["utm_medium"], "twitter");
    assert_eq!(updated["forward_query_params"], true);

    // Clean up
    let _ = client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
}

#[tokio::test]
async fn test_create_mailto_link() {
    let client = authenticated_client();

    // Exact destination string the frontend Email composer builds
    // (regression: multi-recipient create previously 400'd)
    let destination =
        "mailto:test@example.com,test2@example.com?subject=Subject%20test&body=Body%20of%20message";

    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": destination,
            "title": "Email us",
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();

    let status = response.status();
    if status != StatusCode::OK {
        let error_text = response.text().await.unwrap();
        panic!("Expected 200, got {} with error: {}", status, error_text);
    }

    let link: serde_json::Value = response.json().await.unwrap();
    assert_eq!(link["destination_url"], destination);
    assert_eq!(link["status"], "active");

    // Clean up
    let _ = client
        .delete(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .send()
        .await;
}

#[tokio::test]
async fn test_create_mailto_link_with_percent_encoded_at() {
    let client = authenticated_client();

    // RFC 6068 permits percent-encoding the @; must also be accepted
    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "mailto:test%40example.com?subject=Hi",
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let link: serde_json::Value = response.json().await.unwrap();
    let _ = client
        .delete(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .send()
        .await;
}

#[tokio::test]
async fn test_create_mailto_link_rejects_disallowed_params() {
    let client = authenticated_client();

    // RFC 6068 arbitrary header fields (e.g. reply-to) are not allowed
    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "mailto:a@example.com?reply-to=evil@example.com",
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_create_mailto_link_allows_missing_recipient() {
    let client = authenticated_client();

    // The recipient is optional — a subject-only mailto is valid.
    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "mailto:?subject=No%20recipient",
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let link: serde_json::Value = response.json().await.unwrap();
    let _ = client
        .delete(format!(
            "{}/api/links/{}",
            BASE_URL,
            link["id"].as_str().unwrap()
        ))
        .send()
        .await;
}

#[tokio::test]
async fn test_create_mailto_link_rejects_empty() {
    let client = authenticated_client();

    // A bare mailto with no recipient and no headers is still rejected.
    let response = client
        .post(format!("{}/api/links", BASE_URL))
        .json(&json!({
            "destination_url": "mailto:",
            "redirect_type": "301"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_create_mailto_link_rejects_duplicate_headers() {
    let client = authenticated_client();

    // RFC 6068 fields that may occur only once are rejected even when the
    // duplicate differs only by header-name case or percent-encoding.
    for destination_url in [
        "mailto:a@example.com?subject=Hi&SUBJECT=Again",
        "mailto:a@example.com?%73ubject=Hi&subject=Again",
        "mailto:a@example.com?to=b@example.com&to=c@example.com",
    ] {
        let response = client
            .post(format!("{}/api/links", BASE_URL))
            .json(&json!({
                "destination_url": destination_url,
                "redirect_type": "301"
            }))
            .send()
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}
