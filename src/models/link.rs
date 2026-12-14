use crate::utils::now_timestamp;
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

/// Standard Google UTM parameters attached to a link.
/// All fields are optional; only non-empty values are appended to the destination URL.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[allow(clippy::struct_field_names)]
pub struct UtmParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = "google")]
    pub utm_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = "cpc")]
    pub utm_medium: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = "summer_sale")]
    pub utm_campaign: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utm_term: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utm_content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utm_ref: Option<String>,
}

impl UtmParams {
    /// Returns true if at least one field is set to a non-empty value.
    pub fn is_empty(&self) -> bool {
        self.utm_source.as_deref().unwrap_or("").is_empty()
            && self.utm_medium.as_deref().unwrap_or("").is_empty()
            && self.utm_campaign.as_deref().unwrap_or("").is_empty()
            && self.utm_term.as_deref().unwrap_or("").is_empty()
            && self.utm_content.as_deref().unwrap_or("").is_empty()
            && self.utm_ref.as_deref().unwrap_or("").is_empty()
    }

    /// Serialize to a JSON string for DB storage.
    pub fn to_json_string(&self) -> Option<String> {
        if self.is_empty() {
            None
        } else {
            serde_json::to_string(self).ok()
        }
    }

    /// Deserialize from a JSON string from DB.
    pub fn from_json_str(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub enum LinkStatus {
    #[serde(rename = "active")]
    Active,
    #[serde(rename = "disabled")]
    Disabled,
    #[serde(rename = "blocked")]
    Blocked,
}

impl LinkStatus {
    pub const fn as_str(&self) -> &str {
        match self {
            Self::Active => "active",
            Self::Disabled => "disabled",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Link {
    #[schema(example = "link-123456")]
    pub id: String,
    #[schema(example = "org-789")]
    pub org_id: String,
    #[schema(example = "abc123")]
    pub short_code: String,
    #[schema(example = "https://example.com/very/long/url")]
    pub destination_url: String,
    /// Whether destination URLs are rendered as inline `MiniJinja` templates using the restricted subset.
    pub is_template: bool,
    #[schema(example = "My Awesome Link")]
    pub title: Option<String>,
    #[schema(example = "user-123")]
    pub created_by: String,
    #[schema(example = 1_609_459_200)]
    pub created_at: i64,
    #[schema(example = 1_609_459_300)]
    pub updated_at: Option<i64>,
    #[schema(example = 1_640_995_200)]
    pub expires_at: Option<i64>,
    #[schema(example = "active")]
    pub status: LinkStatus,
    #[schema(example = 42)]
    pub click_count: i64,
    #[schema(example = json!(["marketing", "social"]))]
    pub tags: Vec<String>,
    /// UTM parameters baked into this link (Pro+ only).
    pub utm_params: Option<UtmParams>,
    /// Whether to forward visitor query params to the destination (Pro+ only).
    /// None = use org default (resolved at KV write time).
    pub forward_query_params: Option<bool>,
    /// HTTP redirect type: 301 (permanent) or 307 (temporary).
    /// Default is 301 for SEO, 307 available on Pro+ plans.
    #[schema(example = "301")]
    pub redirect_type: String,
    /// iOS-specific destination URL (Business tier feature).
    /// Redirects iPhone/iPad users to this URL instead of the default.
    #[schema(example = "https://apps.apple.com/app/id123456789")]
    pub ios_url: Option<String>,
    /// Android-specific destination URL (Business tier feature).
    /// Redirects Android users to this URL instead of the default.
    #[schema(example = "https://play.google.com/store/apps/details?id=com.example")]
    pub android_url: Option<String>,
    /// Desktop-specific destination URL (Business tier feature).
    /// Redirects desktop users (Windows, macOS, Linux) to this URL instead of the default.
    #[schema(example = "https://example.com/desktop-app")]
    pub desktop_url: Option<String>,
    /// Custom domain this link was created under (immutable after creation).
    /// None means the link uses the default short domain.
    #[schema(example = "go.mybrand.com")]
    pub custom_domain: Option<String>,
}

impl<'de> Deserialize<'de> for Link {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct LinkHelper {
            id: String,
            org_id: String,
            short_code: String,
            destination_url: String,
            #[serde(default)]
            is_template: i64,
            title: Option<String>,
            created_by: String,
            created_at: i64,
            updated_at: Option<i64>,
            expires_at: Option<i64>,
            status: String, // D1 returns TEXT
            click_count: i64,
            utm_params: Option<String>,        // JSON string from D1
            forward_query_params: Option<i64>, // 0/1/NULL from D1
            redirect_type: String,             // "301" or "307"
            ios_url: Option<String>,           // Device routing URL
            android_url: Option<String>,       // Device routing URL
            desktop_url: Option<String>,       // Device routing URL
            custom_domain: Option<String>,     // Custom domain this link belongs to
        }

        let helper = LinkHelper::deserialize(deserializer)?;

        // Parse status string
        let status = match helper.status.as_str() {
            "active" => LinkStatus::Active,
            "blocked" => LinkStatus::Blocked,
            _ => LinkStatus::Disabled, // Default to disabled for unknown values
        };

        // Parse UTM params from JSON string
        let utm_params = helper
            .utm_params
            .as_deref()
            .and_then(UtmParams::from_json_str);

        // Parse forward_query_params: 1 = true, 0 = false, NULL = None
        let forward_query_params = helper.forward_query_params.map(|v| v != 0);

        Ok(Self {
            id: helper.id,
            org_id: helper.org_id,
            short_code: helper.short_code,
            destination_url: helper.destination_url,
            is_template: helper.is_template != 0,
            title: helper.title,
            created_by: helper.created_by,
            created_at: helper.created_at,
            updated_at: helper.updated_at,
            expires_at: helper.expires_at,
            status,
            click_count: helper.click_count,
            tags: Vec::new(), // Populated separately via get_tags_for_links
            utm_params,
            forward_query_params,
            redirect_type: helper.redirect_type,
            ios_url: helper.ios_url,
            android_url: helper.android_url,
            desktop_url: helper.desktop_url,
            custom_domain: helper.custom_domain,
        })
    }
}

/// The data stored in KV for fast redirect lookups
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkMapping {
    pub destination_url: String,
    /// Whether destination URLs must be rendered against the request context.
    #[serde(default)]
    pub is_template: bool,
    pub link_id: String,
    pub expires_at: Option<i64>,
    pub status: LinkStatus,
    /// Resolved UTM params to append on every redirect (Pro+ only).
    /// Missing in old KV entries = no UTM params (safe default).
    #[serde(default)]
    pub utm_params: Option<UtmParams>,
    /// Resolved forwarding flag — org default has already been applied at write time.
    /// Missing in old KV entries = false (safe default: no forwarding).
    #[serde(default)]
    pub forward_query_params: bool,
    /// HTTP redirect type: 301 (permanent) or 307 (temporary).
    /// Missing in old KV entries = "301" (safe default: permanent for SEO).
    #[serde(default = "default_redirect_type")]
    pub redirect_type: String,
    /// iOS-specific destination URL (Business tier feature).
    /// Missing in old KV entries = None (no device routing).
    #[serde(default)]
    pub ios_url: Option<String>,
    /// Android-specific destination URL (Business tier feature).
    /// Missing in old KV entries = None (no device routing).
    #[serde(default)]
    pub android_url: Option<String>,
    /// Desktop-specific destination URL (Business tier feature).
    /// Missing in old KV entries = None (no device routing).
    #[serde(default)]
    pub desktop_url: Option<String>,
}

fn default_redirect_type() -> String {
    "301".to_string()
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateLinkRequest {
    #[schema(example = "https://example.com/very/long/url")]
    pub destination_url: String,
    /// Render destination URLs as inline `MiniJinja` templates using the restricted subset.
    #[serde(default)]
    pub is_template: bool,
    #[schema(example = "my-custom-code")]
    pub short_code: Option<String>,
    #[schema(example = "My Awesome Link")]
    pub title: Option<String>,
    #[schema(example = 1_640_995_200)]
    pub expires_at: Option<i64>,
    #[schema(example = json!(["marketing", "social"]))]
    pub tags: Option<Vec<String>>,
    pub utm_params: Option<UtmParams>,
    pub forward_query_params: Option<bool>,
    /// HTTP redirect type: 301 (permanent) or 307 (temporary).
    /// Default is 301, available on Pro+ plans.
    #[serde(default = "default_redirect_type")]
    #[schema(example = "301")]
    pub redirect_type: String,
    /// iOS-specific destination URL (Business tier feature).
    #[schema(example = "https://apps.apple.com/app/id123456789")]
    pub ios_url: Option<String>,
    /// Android-specific destination URL (Business tier feature).
    #[schema(example = "https://play.google.com/store/apps/details?id=com.example")]
    pub android_url: Option<String>,
    /// Desktop-specific destination URL (Business tier feature).
    #[schema(example = "https://example.com/desktop-app")]
    pub desktop_url: Option<String>,
    /// Custom domain to associate this link with (must be an active domain on the org).
    /// Immutable after creation. None = use default short domain.
    #[schema(example = "go.mybrand.com")]
    pub custom_domain: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UpdateLinkRequest {
    #[schema(example = "https://example.com/new/url")]
    pub destination_url: Option<String>,
    /// Change whether destination URLs are rendered as restricted-subset templates.
    pub is_template: Option<bool>,
    #[schema(example = "Updated Title")]
    pub title: Option<String>,
    #[schema(example = "disabled")]
    pub status: Option<LinkStatus>,
    /// Expiration timestamp (Unix timestamp in seconds). Set to clear expiration.
    #[schema(example = 1_640_995_200)]
    pub expires_at: Option<i64>,
    /// Set to true to clear the expiration date
    #[schema(example = false)]
    pub clear_expiration: Option<bool>,
    #[schema(example = json!(["updated", "tag"]))]
    pub tags: Option<Vec<String>>,
    pub utm_params: Option<UtmParams>,
    pub forward_query_params: Option<bool>,
    /// HTTP redirect type: 301 (permanent) or 307 (temporary).
    /// Available on Pro+ plans.
    #[schema(example = "307")]
    pub redirect_type: Option<String>,
    /// iOS-specific destination URL (Business tier feature).
    /// Set to clear the iOS URL.
    #[schema(example = "https://apps.apple.com/app/id123456789")]
    pub ios_url: Option<String>,
    /// Set to true to clear the iOS URL
    #[schema(example = false)]
    pub clear_ios_url: Option<bool>,
    /// Android-specific destination URL (Business tier feature).
    /// Set to clear the Android URL.
    #[schema(example = "https://play.google.com/store/apps/details?id=com.example")]
    pub android_url: Option<String>,
    /// Set to true to clear the Android URL
    #[schema(example = false)]
    pub clear_android_url: Option<bool>,
    /// Desktop-specific destination URL (Business tier feature).
    /// Set to clear the Desktop URL.
    #[schema(example = "https://example.com/desktop-app")]
    pub desktop_url: Option<String>,
    /// Set to true to clear the Desktop URL
    #[schema(example = false)]
    pub clear_desktop_url: Option<bool>,
}

impl Link {
    #[allow(dead_code)] // Used in tests and reserved for future expiration checks
    pub fn is_expired(&self) -> bool {
        if let Some(expires_at) = self.expires_at {
            let now = now_timestamp();
            return now > expires_at;
        }
        false
    }

    /// Build a `LinkMapping` for KV storage.
    /// `resolved_forward` is the effective forwarding flag after applying the org default
    /// when `self.forward_query_params` is `None`.
    pub fn to_mapping(&self, resolved_forward: bool) -> LinkMapping {
        LinkMapping {
            destination_url: self.destination_url.clone(),
            is_template: self.is_template,
            link_id: self.id.clone(),
            expires_at: self.expires_at,
            status: self.status.clone(),
            utm_params: self.utm_params.clone(),
            forward_query_params: resolved_forward,
            redirect_type: self.redirect_type.clone(),
            ios_url: self.ios_url.clone(),
            android_url: self.android_url.clone(),
            desktop_url: self.desktop_url.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_link_is_expired_returns_false_when_no_expiration() {
        let link = Link {
            id: "test-id".to_string(),
            org_id: "org-id".to_string(),
            short_code: "abc123".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: false,
            title: None,
            created_by: "user-id".to_string(),
            created_at: 1000000,
            updated_at: None,
            expires_at: None, // No expiration
            status: LinkStatus::Active,
            click_count: 0,
            tags: Vec::new(),
            utm_params: None,
            forward_query_params: None,
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            custom_domain: None,
        };
        assert!(!link.is_expired());
    }

    #[test]
    fn test_link_is_expired_returns_false_when_not_expired() {
        let future_timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + 3600; // 1 hour in future

        let link = Link {
            id: "test-id".to_string(),
            org_id: "org-id".to_string(),
            short_code: "abc123".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: false,
            title: None,
            created_by: "user-id".to_string(),
            created_at: 1000000,
            updated_at: None,
            expires_at: Some(future_timestamp),
            status: LinkStatus::Active,
            click_count: 0,
            tags: Vec::new(),
            utm_params: None,
            forward_query_params: None,
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            custom_domain: None,
        };
        assert!(!link.is_expired());
    }

    #[test]
    fn test_link_is_expired_returns_true_when_expired() {
        let past_timestamp = 1000000; // Very old timestamp (Jan 1970)

        let link = Link {
            id: "test-id".to_string(),
            org_id: "org-id".to_string(),
            short_code: "abc123".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: false,
            title: None,
            created_by: "user-id".to_string(),
            created_at: 1000000,
            updated_at: None,
            expires_at: Some(past_timestamp),
            status: LinkStatus::Active,
            click_count: 0,
            tags: Vec::new(),
            utm_params: None,
            forward_query_params: None,
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            custom_domain: None,
        };
        assert!(link.is_expired());
    }

    #[test]
    fn test_link_to_mapping_conversion() {
        let link = Link {
            id: "link-123".to_string(),
            org_id: "org-456".to_string(),
            short_code: "abc123".to_string(),
            destination_url: "https://example.com/path".to_string(),
            is_template: false,
            title: Some("Test Link".to_string()),
            created_by: "user-789".to_string(),
            created_at: 1000000,
            updated_at: None,
            expires_at: Some(2000000),
            status: LinkStatus::Active,
            click_count: 42,
            tags: Vec::new(),
            utm_params: None,
            forward_query_params: None,
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            custom_domain: None,
        };

        let mapping = link.to_mapping(false);

        assert_eq!(mapping.destination_url, "https://example.com/path");
        assert_eq!(mapping.link_id, "link-123");
        assert_eq!(mapping.expires_at, Some(2000000));
        assert!(matches!(mapping.status, LinkStatus::Active));
        assert!(!mapping.forward_query_params);
    }

    #[test]
    fn test_link_to_mapping_preserves_all_fields() {
        let link = Link {
            id: "id-1".to_string(),
            org_id: "org-1".to_string(),
            short_code: "test".to_string(),
            destination_url: "https://test.com".to_string(),
            is_template: false,
            title: None,
            created_by: "user-1".to_string(),
            created_at: 123456,
            updated_at: Some(789012),
            expires_at: None,
            status: LinkStatus::Disabled,
            click_count: 100,
            tags: Vec::new(),
            utm_params: None,
            forward_query_params: None,
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            custom_domain: None,
        };

        let mapping = link.to_mapping(false);

        assert_eq!(mapping.destination_url, link.destination_url);
        assert_eq!(mapping.link_id, link.id);
        assert_eq!(mapping.expires_at, link.expires_at);
        assert!(matches!(mapping.status, LinkStatus::Disabled));
    }

    #[test]
    fn test_utm_params_is_empty() {
        let empty = UtmParams::default();
        assert!(empty.is_empty());

        let non_empty = UtmParams {
            utm_source: Some("twitter".to_string()),
            ..Default::default()
        };
        assert!(!non_empty.is_empty());
    }

    #[test]
    fn test_utm_params_to_json_string() {
        let params = UtmParams {
            utm_source: Some("google".to_string()),
            utm_medium: Some("cpc".to_string()),
            utm_campaign: None,
            utm_term: None,
            utm_content: None,
            utm_ref: None,
        };
        let json = params.to_json_string();
        assert!(json.is_some());
        let parsed: UtmParams = serde_json::from_str(&json.unwrap()).unwrap();
        assert_eq!(parsed.utm_source, Some("google".to_string()));
        assert_eq!(parsed.utm_medium, Some("cpc".to_string()));
    }

    #[test]
    fn test_link_to_mapping_with_utm_and_forwarding() {
        let utm = UtmParams {
            utm_source: Some("twitter".to_string()),
            utm_medium: Some("social".to_string()),
            utm_campaign: None,
            utm_term: None,
            utm_content: None,
            utm_ref: None,
        };
        let link = Link {
            id: "id-2".to_string(),
            org_id: "org-2".to_string(),
            short_code: "test2".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: false,
            title: None,
            created_by: "user-2".to_string(),
            created_at: 123456,
            updated_at: None,
            expires_at: None,
            status: LinkStatus::Active,
            click_count: 0,
            tags: Vec::new(),
            utm_params: Some(utm.clone()),
            forward_query_params: Some(true),
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            custom_domain: None,
        };

        let mapping = link.to_mapping(true);
        assert!(mapping.forward_query_params);
        assert_eq!(mapping.utm_params, Some(utm));
    }
}

#[cfg(test)]
mod redirect_type_tests {
    use super::*;
    use serde_json;

    #[test]
    fn test_create_link_request_default_redirect_type() {
        let json = r#"{"destination_url": "https://example.com"}"#;
        let request: CreateLinkRequest = serde_json::from_str(json).unwrap();
        assert_eq!(request.redirect_type, "301");
        assert!(!request.is_template);
    }

    #[test]
    fn test_create_link_request_explicit_301() {
        let json = r#"{"destination_url": "https://example.com", "redirect_type": "301"}"#;
        let request: CreateLinkRequest = serde_json::from_str(json).unwrap();
        assert_eq!(request.redirect_type, "301");
    }

    #[test]
    fn test_create_link_request_explicit_307() {
        let json = r#"{"destination_url": "https://example.com", "redirect_type": "307"}"#;
        let request: CreateLinkRequest = serde_json::from_str(json).unwrap();
        assert_eq!(request.redirect_type, "307");
    }

    #[test]
    fn test_create_link_request_invalid_redirect_type() {
        let json = r#"{"destination_url": "https://example.com", "redirect_type": "404"}"#;
        let request: CreateLinkRequest = serde_json::from_str(json).unwrap();
        // Should accept any string, validation happens at runtime
        assert_eq!(request.redirect_type, "404");
    }

    #[test]
    fn test_update_link_request_optional_redirect_type() {
        let json = r#"{"destination_url": "https://example.com"}"#;
        let request: UpdateLinkRequest = serde_json::from_str(json).unwrap();
        assert_eq!(request.redirect_type, None);
    }

    #[test]
    fn test_update_link_request_with_redirect_type() {
        let json = r#"{"destination_url": "https://example.com", "redirect_type": "307"}"#;
        let request: UpdateLinkRequest = serde_json::from_str(json).unwrap();
        assert_eq!(request.redirect_type, Some("307".to_string()));
    }

    #[test]
    fn test_link_serialization_includes_redirect_type() {
        let link = Link {
            id: "test-id".to_string(),
            org_id: "org-1".to_string(),
            short_code: "test".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: false,
            title: Some("Test".to_string()),
            created_by: "user-1".to_string(),
            created_at: 1234567890,
            updated_at: Some(1234567890),
            expires_at: None,
            status: LinkStatus::Active,
            click_count: 0,
            tags: vec![],
            utm_params: None,
            forward_query_params: None,
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            custom_domain: None,
        };

        let json = serde_json::to_string(&link).unwrap();
        assert!(json.contains("\"redirect_type\":\"301\""));
    }

    #[test]
    fn test_link_deserialization_with_redirect_type() {
        let json = r#"{
            "id": "test-id",
            "org_id": "org-1",
            "short_code": "test",
            "destination_url": "https://example.com",
            "title": "Test",
            "created_by": "user-1",
            "created_at": 1234567890,
            "updated_at": 1234567890,
            "expires_at": null,
            "status": "active",
            "click_count": 0,
            "tags": [],
            "utm_params": null,
            "forward_query_params": null,
            "redirect_type": "307"
        }"#;

        let link: Link = serde_json::from_str(json).unwrap();
        assert_eq!(link.redirect_type, "307");
        assert!(!link.is_template);
    }

    #[test]
    fn test_old_link_mapping_defaults_to_static() {
        let mapping: LinkMapping = serde_json::from_str(
            r#"{
                "destination_url":"https://example.com",
                "link_id":"link-1",
                "expires_at":null,
                "status":"active"
            }"#,
        )
        .unwrap();
        assert!(!mapping.is_template);
    }
}
