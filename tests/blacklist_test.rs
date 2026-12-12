use reqwest::StatusCode;

mod common;
use common::*;

#[tokio::test]
async fn test_url_blocking_with_normalization() {
    let auth_client = authenticated_client();

    // Block a URL without trailing slash
    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": "http://example.com",
            "match_type": "exact",
            "reason": "Test blocking with normalization"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(block_response.status(), StatusCode::OK);

    // Try to create a link with trailing slash - should be blocked
    let create_response = create_test_link_expect_error("http://example.com/", None).await;
    assert!(
        create_response.contains("blocked")
            || create_response.contains("Destination URL is blocked")
    );

    // Try to create a link with query parameters - should NOT be blocked (different content)
    let create_response2 =
        create_test_link_expect_error("http://example.com?param=value", None).await;
    // Query parameters point to potentially different content, so they should NOT be blocked by exact match
    assert!(
        !create_response2.contains("blocked")
            && !create_response2.contains("Destination URL is blocked")
    );

    // Try to create a link with www prefix - should be blocked
    let create_response3 = create_test_link_expect_error("http://www.example.com", None).await;
    assert!(
        create_response3.contains("blocked")
            || create_response3.contains("Destination URL is blocked")
    );

    // Try to create a link with default port - should be blocked
    let create_response4 = create_test_link_expect_error("http://example.com:80", None).await;
    assert!(
        create_response4.contains("blocked")
            || create_response4.contains("Destination URL is blocked")
    );

    // Clean up - remove from blacklist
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
            if matches!(
                entry["destination"].as_str(),
                Some("http://example.com") | Some("http://example.com/")
            ) {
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
async fn test_url_blocking_domain_match_still_works() {
    let auth_client = authenticated_client();

    // Block a domain
    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": "example.com",
            "match_type": "domain",
            "reason": "Test domain blocking"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(block_response.status(), StatusCode::OK);

    // Try to create a link with subdomain - should be blocked
    let create_response = create_test_link_expect_error("http://subdomain.example.com", None).await;
    assert!(
        create_response.contains("blocked")
            || create_response.contains("Destination URL is blocked")
    );

    // Clean up - remove from blacklist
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
            if entry["destination"].as_str() == Some("example.com") {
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
async fn test_prevent_duplicate_blacklist() {
    let auth_client = authenticated_client();

    // Generate a unique URL for this test
    let unique_url = format!("http://duplicate-test-{}.com", uuid::Uuid::new_v4());

    // The URL will be normalized to add a trailing slash, so we need to use the normalized version for comparison
    let normalized_url = format!("{}/", unique_url);

    // Block a URL
    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": unique_url,
            "match_type": "exact",
            "reason": "First block"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(block_response.status(), StatusCode::OK);
    let first_response: serde_json::Value = block_response.json().await.unwrap();
    assert_eq!(first_response["success"], true);

    // Try to block the same URL again
    let duplicate_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": unique_url,
            "match_type": "exact",
            "reason": "Duplicate block"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(duplicate_response.status(), StatusCode::OK);
    let duplicate_result: serde_json::Value = duplicate_response.json().await.unwrap();
    assert_eq!(duplicate_result["success"], false);
    assert_eq!(duplicate_result["already_blocked"], true);
    assert_eq!(
        duplicate_result["message"],
        "Destination is already blocked"
    );

    // Verify only one entry exists in the blacklist
    let blacklist_entries: serde_json::Value = auth_client
        .get(format!("{}/api/admin/blacklist", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    if let Some(entries) = blacklist_entries.as_array() {
        let duplicate_entries = entries
            .iter()
            .filter(|e| e["destination"].as_str() == Some(&normalized_url))
            .count();
        assert_eq!(duplicate_entries, 1, "Should only have one blacklist entry");
    }

    // Clean up
    if let Some(entries) = blacklist_entries.as_array() {
        for entry in entries {
            if entry["destination"].as_str() == Some(&normalized_url) {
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
async fn test_domain_blocking_functionality() {
    let auth_client = authenticated_client();

    // Block a domain
    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": "example.com",
            "match_type": "domain",
            "reason": "Test domain blocking"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(block_response.status(), StatusCode::OK);
    let response: serde_json::Value = block_response.json().await.unwrap();
    assert_eq!(response["success"], true);

    // Test that URLs from this domain are blocked
    let test_urls = vec![
        "http://example.com",
        "https://example.com",
        "http://example.com/path",
        "https://example.com/path?param=value",
        "http://subdomain.example.com",
        "https://subdomain.example.com/path",
    ];

    for url in test_urls {
        let create_response = create_test_link_expect_error(url, None).await;
        assert!(
            create_response.contains("blocked")
                || create_response.contains("Destination URL is blocked"),
            "URL {} should be blocked by domain rule",
            url
        );
    }

    // Test that URLs from other domains are not blocked
    let other_domain_response = create_test_link("http://otherdomain.com", None).await;
    let other_response_text = other_domain_response.text().await.unwrap();
    assert!(other_response_text.contains("id"));

    // Clean up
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
            if entry["destination"].as_str() == Some("example.com") {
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
async fn test_blacklist_domain_rejects_empty_extraction() {
    let auth_client = authenticated_client();
    let reason = format!("empty-domain-test-{}", uuid::Uuid::new_v4().simple());

    for destination in ["", "   ", "mailto:?subject=Hi", "javascript:alert(1)"] {
        let response = auth_client
            .post(format!("{}/api/admin/blacklist", BASE_URL))
            .json(&serde_json::json!({
                "destination": destination,
                "match_type": "domain",
                "reason": reason
            }))
            .send()
            .await
            .unwrap();

        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "destination {destination:?} must not create an empty domain rule"
        );
    }
}

#[tokio::test]
async fn test_mailto_domain_blacklist_extraction_and_cascade_safety() {
    let auth_client = authenticated_client();
    let test_id = uuid::Uuid::new_v4().simple();
    let blocked_domain = format!("blocked-{test_id}.example");
    let unrelated_domain = format!("unrelated-{test_id}.example");
    let reason = format!("mailto-domain-test-{test_id}");

    // An existing unrelated mailto link must survive adding a domain rule for
    // a different recipient domain. This is the regression coverage for the
    // historical empty-domain rule, whose substring match could block everything.
    let create_response = create_test_link(
        &format!("mailto:someone@{unrelated_domain}"),
        Some("Unrelated email"),
    )
    .await;
    assert_eq!(create_response.status(), StatusCode::OK);
    let unrelated_link: serde_json::Value = create_response.json().await.unwrap();
    let unrelated_link_id = unrelated_link["id"].as_str().unwrap().to_string();

    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": format!("mailto:victim@{blocked_domain}"),
            "match_type": "domain",
            "reason": reason
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);
    let block_result: serde_json::Value = block_response.json().await.unwrap();
    assert_eq!(block_result["success"], true);
    assert_eq!(block_result["blocked_links"].as_i64(), Some(0));

    let blacklist_entries: serde_json::Value = auth_client
        .get(format!("{}/api/admin/blacklist", BASE_URL))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let entry = blacklist_entries
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["reason"].as_str() == Some(reason.as_str()))
        .expect("blacklist entry should exist");
    assert_eq!(entry["destination"].as_str(), Some(blocked_domain.as_str()));

    let get_response = auth_client
        .get(format!("{}/api/links/{}", BASE_URL, unrelated_link_id))
        .send()
        .await
        .unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let fetched_link: serde_json::Value = get_response.json().await.unwrap();
    assert_eq!(fetched_link["status"], "active");

    let _ = auth_client
        .delete(format!("{}/api/links/{}", BASE_URL, unrelated_link_id))
        .send()
        .await;
    cleanup_blacklist_entries_with_reason(&reason).await;
}

#[tokio::test]
async fn test_mailto_domain_blacklist_checks_all_recipient_fields() {
    let auth_client = authenticated_client();
    let test_id = uuid::Uuid::new_v4().simple();
    let blocked_domain = format!("all-recipients-{test_id}.example");
    let reason = format!("mailto-all-recipients-{test_id}");

    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": blocked_domain,
            "match_type": "domain",
            "reason": reason
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);

    let uppercase_domain = blocked_domain.to_ascii_uppercase();
    let cases = [
        (
            "later path recipient",
            format!("mailto:benign@good.example,victim@{blocked_domain}"),
        ),
        (
            "to query recipient",
            format!("mailto:benign@good.example?to=victim@{blocked_domain}"),
        ),
        (
            "cc recipient",
            format!("mailto:benign@good.example?cc=victim@{blocked_domain}"),
        ),
        (
            "bcc recipient",
            format!("mailto:benign@good.example?bcc=victim@{blocked_domain}"),
        ),
        (
            "uppercase recipient domain",
            format!("mailto:benign@good.example?cc=victim@{uppercase_domain}"),
        ),
    ];

    for (case_name, destination) in cases {
        let create_response = create_test_link_expect_error(&destination, None).await;
        assert!(
            create_response.contains("blocked")
                || create_response.contains("Destination URL is blocked"),
            "{case_name} should be blocked: {destination}"
        );
    }

    cleanup_blacklist_entries_with_reason(&reason).await;
}

#[tokio::test]
async fn test_mailto_domain_blacklist_cascades_to_existing_later_recipients() {
    let auth_client = authenticated_client();
    let test_id = uuid::Uuid::new_v4().simple();
    let blocked_domain = format!("cascade-{test_id}.example");
    let reason = format!("mailto-cascade-test-{test_id}");

    let create_response = create_test_link(
        &format!("mailto:benign@good.example?cc=victim@{blocked_domain}"),
        Some("Cascade target"),
    )
    .await;
    assert_eq!(create_response.status(), StatusCode::OK);
    let link: serde_json::Value = create_response.json().await.unwrap();
    let link_id = link["id"].as_str().unwrap().to_string();
    let short_code = link["short_code"].as_str().unwrap().to_string();
    assert_eq!(link["status"], "active");

    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": blocked_domain,
            "match_type": "domain",
            "reason": reason
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);
    let block_result: serde_json::Value = block_response.json().await.unwrap();
    assert_eq!(block_result["blocked_links"].as_i64(), Some(1));

    // `blocked_links == 1` is only returned after the database status update
    // succeeds. The normal user-facing detail endpoint intentionally hides
    // blocked links, so the public redirect below is the observable assertion.
    // The cascade also removes the KV mapping, so visitors no longer receive
    // the interstitial for the blocked mailto destination.
    let public_response = test_client()
        .get(format!("{}/{}", BASE_URL, short_code))
        .send()
        .await
        .unwrap();
    assert_eq!(public_response.status(), StatusCode::FOUND);
    let location = public_response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        location.ends_with("/404"),
        "blocked mailto should redirect to /404, got: {location}"
    );

    let _ = auth_client
        .delete(format!("{}/api/links/{}", BASE_URL, link_id))
        .send()
        .await;
    cleanup_blacklist_entries_with_reason(&reason).await;
}

#[tokio::test]
async fn test_mailto_exact_blacklist_canonicalizes_equivalent_forms() {
    let auth_client = authenticated_client();
    let test_id = uuid::Uuid::new_v4().simple();
    let domain = format!("exact-{test_id}.example");
    let uppercase_domain = domain.to_ascii_uppercase();
    let reason = format!("mailto-exact-test-{test_id}");

    let blocked_input =
        format!("mailto:second@{domain},first%40{domain}?body=Body&%73ubject=Hello");
    let block_response = auth_client
        .post(format!("{}/api/admin/blacklist", BASE_URL))
        .json(&serde_json::json!({
            "destination": blocked_input,
            "match_type": "exact",
            "reason": reason
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(block_response.status(), StatusCode::OK);
    let block_result: serde_json::Value = block_response.json().await.unwrap();
    assert_eq!(block_result["success"], true);

    let equivalent_destinations = [
        format!("mailto:first@{domain},second@{domain}?subject=Hello&body=Body"),
        format!(
            "mailto:second%40{uppercase_domain},first%40{uppercase_domain}?body=Body&subject=Hello"
        ),
    ];

    for destination in equivalent_destinations {
        let create_response = create_test_link_expect_error(&destination, None).await;
        assert!(
            create_response.contains("blocked")
                || create_response.contains("Destination URL is blocked"),
            "equivalent mailto should be blocked: {destination}"
        );
    }

    // Recipient lists and message text remain semantically significant.
    let different_destinations = [
        format!("mailto:first@{domain},second@{domain}?subject=Different&body=Body"),
        format!("mailto:first@{domain}?subject=Hello&body=Body"),
    ];
    for destination in different_destinations {
        let create_response = create_test_link(&destination, None).await;
        assert_eq!(
            create_response.status(),
            StatusCode::OK,
            "semantically different mailto should not be exactly blocked: {destination}"
        );
        let link: serde_json::Value = create_response.json().await.unwrap();
        let _ = auth_client
            .delete(format!(
                "{}/api/links/{}",
                BASE_URL,
                link["id"].as_str().unwrap()
            ))
            .send()
            .await;
    }

    cleanup_blacklist_entries_with_reason(&reason).await;
}

async fn cleanup_blacklist_entries_with_reason(reason: &str) {
    let auth_client = authenticated_client();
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
            if entry["reason"].as_str() == Some(reason) {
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
