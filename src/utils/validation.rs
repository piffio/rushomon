use crate::utils::short_code::MAX_SHORT_CODE_LENGTH;
use crate::utils::template::validate_redirect_template;
use crate::utils::template_policy::validate_template_host_policy;
use url::Url;

/// Reserved short codes that cannot be used (prevent conflicts with routes)
const RESERVED_CODES: &[&str] = &[
    "api",
    "auth",
    "login",
    "logout",
    "dashboard",
    "admin",
    "static",
    "assets",
    "docs",
    "about",
    "help",
    "terms",
    "privacy",
    // Brand and navigation codes
    "rushomon",
    "download",
    "app",
    "go",
    "get",
    "blog",
    "pricing",
    "settings",
    "support",
    "contact",
    "link",
    "links",
    "signup",
    "register",
    "news",
    "team",
    "careers",
    "home",
    "index",
];

/// Normalize a tag name: trim whitespace, collapse internal spaces, max 50 chars.
/// Returns `None` if the result is empty or exceeds the length limit.
#[must_use]
pub fn normalize_tag(tag: &str) -> Option<String> {
    let normalized: String = tag.split_whitespace().collect::<Vec<&str>>().join(" ");
    if normalized.is_empty() || normalized.len() > 50 {
        None
    } else {
        Some(normalized)
    }
}

/// Validate and canonicalize an organization domain name (for JIT provisioning).
///
/// Returns the canonical lowercase ASCII domain, or an error message.
///
/// # Errors
///
/// Returns an error message describing the validation failure.
///
/// Rules: ASCII only (internationalized names must be given in punycode),
/// at most 253 chars, two or more labels, each label 1–63 chars of
/// alphanumeric+hyphen with no leading/trailing hyphen. A single trailing
/// root dot is accepted and stripped.
pub fn validate_org_domain(input: &str) -> Result<String, String> {
    let trimmed = input.trim().to_lowercase();
    let without_root_dot = trimmed.strip_suffix('.').unwrap_or(&trimmed);

    if without_root_dot.is_empty() {
        return Err("Domain is required".to_string());
    }
    if !without_root_dot.is_ascii() {
        return Err("Domain must be ASCII (use punycode for internationalized names)".to_string());
    }
    if without_root_dot.len() > 253 {
        return Err("Domain is too long (max 253 characters)".to_string());
    }

    let labels: Vec<&str> = without_root_dot.split('.').collect();
    if labels.len() < 2 {
        return Err("Domain must contain at least one dot (e.g. example.com)".to_string());
    }
    for label in &labels {
        if label.is_empty() {
            return Err("Domain contains an empty label".to_string());
        }
        if label.len() > 63 {
            return Err("Domain label is too long (max 63 characters)".to_string());
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err("Domain labels cannot start or end with a hyphen".to_string());
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("Domain labels may only contain letters, numbers, and hyphens".to_string());
        }
    }

    Ok(without_root_dot.to_string())
}

/// Validate a destination URL
/// Must be http, https, or mailto scheme
///
/// # Errors
///
/// Returns an error if the operation cannot be completed.
pub fn validate_url(url_str: &str) -> Result<String, String> {
    match Url::parse(url_str) {
        Ok(url) => match url.scheme() {
            "http" | "https" => Ok(url.to_string()),
            "mailto" => {
                crate::utils::mailto::validate_mailto(&url)?;
                Ok(url.to_string())
            }
            scheme => Err(format!(
                "Invalid URL scheme: {scheme}. Only http, https, and mailto are allowed"
            )),
        },
        Err(e) => Err(format!("Invalid URL: {e}")),
    }
}

/// Validate an absolute HTTP or HTTPS URL.
///
/// Unlike `validate_url`, this intentionally excludes `mailto:` for contexts
/// such as rendered redirect templates that must produce a web redirect.
///
/// # Errors
///
/// Returns an error if the URL is malformed or uses a non-web scheme.
pub fn validate_http_url(url_str: &str) -> Result<String, String> {
    match Url::parse(url_str) {
        Ok(url) => match url.scheme() {
            "http" | "https" => Ok(url.to_string()),
            scheme => Err(format!(
                "Invalid URL scheme: {scheme}. Only http and https are allowed"
            )),
        },
        Err(e) => Err(format!("Invalid URL: {e}")),
    }
}

/// Validate and normalize a static destination or compile an inline redirect template.
///
/// # Errors
///
/// Returns an error when the destination is empty, the static URL is invalid, or the template is invalid.
pub fn validate_destination(destination: &str, is_template: bool) -> Result<String, String> {
    let destination = destination.trim();
    if destination.is_empty() {
        return Err("Destination cannot be empty".to_string());
    }
    if is_template {
        validate_redirect_template(destination).map_err(|error| error.to_string())?;
        Ok(destination.to_string())
    } else {
        validate_url(destination)
    }
}

/// Validate a destination and apply the instance's fixed-origin policy to templates.
///
/// Static destinations are intentionally unaffected by the template host policy.
///
/// # Errors
///
/// Returns an error when the destination is invalid or violates the template host policy.
pub fn validate_destination_with_template_policy(
    destination: &str,
    is_template: bool,
    dynamic_hosts_enabled: bool,
) -> Result<String, String> {
    let validated = validate_destination(destination, is_template)?;
    if is_template {
        validate_template_host_policy(&validated, dynamic_hosts_enabled)?;
    }
    Ok(validated)
}

/// Validate a custom short code
/// Rules:
/// - 1-100 characters long
/// - Alphanumeric, hyphens, and forward slashes (a-z, A-Z, 0-9, -, /)
/// - Cannot start or end with hyphen or forward slash
/// - Cannot contain consecutive forward slashes
/// - Max 3 segments separated by slashes
/// - Each segment 1-50 characters
/// - No segment can be a reserved word
///
/// # Errors
///
/// Returns an error if the operation cannot be completed.
pub fn validate_short_code(code: &str) -> Result<(), String> {
    // Check length (Absolute system bounds)
    if code.is_empty() || code.len() > MAX_SHORT_CODE_LENGTH {
        return Err(format!(
            "Short code must be between 1 and {MAX_SHORT_CODE_LENGTH} characters long"
        ));
    }

    // Check charset: alphanumeric, hyphens, and forward slashes only
    if !code
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '/')
    {
        return Err(
            "Short code must contain only letters, numbers, hyphens, and forward slashes"
                .to_string(),
        );
    }

    // No leading or trailing hyphens or slashes
    if code.starts_with('-') || code.ends_with('-') {
        return Err("Short code cannot start or end with a hyphen".to_string());
    }
    if code.starts_with('/') || code.ends_with('/') {
        return Err("Short code cannot start or end with a forward slash".to_string());
    }

    // No consecutive forward slashes
    if code.contains("//") {
        return Err("Short code cannot contain consecutive forward slashes".to_string());
    }

    // Segment validation
    let segments: Vec<&str> = code.split('/').collect();
    if segments.len() > 3 {
        return Err("Short code can have at most 3 segments separated by slashes".to_string());
    }

    for segment in segments {
        if segment.is_empty() || segment.len() > 50 {
            return Err("Each segment must be 1-50 characters long".to_string());
        }
        if segment.starts_with('-') || segment.ends_with('-') {
            return Err("Segment cannot start or end with a hyphen".to_string());
        }
        if RESERVED_CODES.contains(&segment.to_lowercase().as_str()) {
            return Err(format!("Segment '{segment}' is reserved"));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // URL Validation Tests
    #[test]
    fn test_validate_url_accepts_https() {
        assert!(validate_url("https://example.com").is_ok());
    }

    #[test]
    fn test_validate_url_accepts_http() {
        assert!(validate_url("http://example.com").is_ok());
    }

    #[test]
    fn test_validate_url_accepts_with_path() {
        assert!(validate_url("https://example.com/path/to/page").is_ok());
    }

    #[test]
    fn test_validate_url_accepts_with_query() {
        assert!(validate_url("https://example.com?foo=bar&baz=qux").is_ok());
    }

    #[test]
    fn test_validate_url_accepts_with_fragment() {
        assert!(validate_url("https://example.com/page#section").is_ok());
    }

    #[test]
    fn test_validate_url_rejects_javascript() {
        assert!(validate_url("javascript:alert(1)").is_err());
    }

    #[test]
    fn test_validate_url_rejects_file() {
        assert!(validate_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn test_validate_url_rejects_data() {
        assert!(validate_url("data:text/html,<script>alert(1)</script>").is_err());
    }

    #[test]
    fn test_validate_url_rejects_ftp() {
        assert!(validate_url("ftp://example.com").is_err());
    }

    #[test]
    fn test_validate_url_rejects_malformed() {
        assert!(validate_url("not a url").is_err());
        assert!(validate_url("").is_err());
        assert!(validate_url("htp://example.com").is_err()); // typo in scheme
    }

    #[test]
    fn test_validate_url_accepts_mailto() {
        assert!(validate_url("mailto:user@example.com").is_ok());
        assert!(validate_url("mailto:user@example.com?subject=Hi&body=There").is_ok());
        assert!(validate_url("mailto:a@example.com,b@example.com?cc=c@example.com").is_ok());
        assert!(validate_url("mailto:?subject=No%20recipient").is_ok()); // recipient optional
    }

    #[test]
    fn test_validate_http_url_rejects_mailto() {
        assert!(validate_http_url("https://example.com").is_ok());
        assert!(validate_http_url("mailto:user@example.com").is_err());
    }

    #[test]
    fn test_validate_url_rejects_invalid_mailto() {
        assert!(validate_url("mailto:").is_err()); // empty: no recipient and no headers
        assert!(validate_url("mailto:not-an-email").is_err()); // malformed address
        assert!(validate_url("mailto:a@b.com?reply-to=evil@x.com").is_err()); // disallowed param
    }

    // Short Code Validation Tests
    #[test]
    fn test_validate_short_code_accepts_alphanumeric() {
        assert!(validate_short_code("abc123").is_ok());
        assert!(validate_short_code("ABC123").is_ok());
        assert!(validate_short_code("aBc123").is_ok());
    }

    #[test]
    fn test_validate_short_code_accepts_valid_length() {
        assert!(validate_short_code("a").is_ok()); // 1 char - minimum

        // Dynamically build a string of exactly MAX_SHORT_CODE_LENGTH characters,
        // split by a '/' so no individual segment exceeds the 50-char limit
        let half = (MAX_SHORT_CODE_LENGTH - 1) / 2;
        let rest = MAX_SHORT_CODE_LENGTH - 1 - half;
        let max_code = format!("{}/{}", "a".repeat(half), "b".repeat(rest));

        assert!(validate_short_code(&max_code).is_ok());
    }

    #[test]
    fn test_validate_short_code_accepts_only_letters() {
        assert!(validate_short_code("abc").is_ok());
        assert!(validate_short_code("ABCD").is_ok());
    }

    #[test]
    fn test_validate_short_code_accepts_only_numbers() {
        assert!(validate_short_code("1234").is_ok());
        assert!(validate_short_code("567890").is_ok());
    }

    #[test]
    fn test_validate_short_code_rejects_too_short() {
        assert!(validate_short_code("").is_err());
    }

    #[test]
    fn test_validate_short_code_rejects_too_long() {
        assert!(validate_short_code(&"a".repeat(101)).is_err()); // 101 chars
        assert!(validate_short_code(&"a".repeat(200)).is_err());
    }

    #[test]
    fn test_validate_short_code_rejects_special_chars() {
        assert!(validate_short_code("abc_123").is_err()); // underscore
        assert!(validate_short_code("abc.123").is_err()); // period
        assert!(validate_short_code("abc 123").is_err()); // space
        assert!(validate_short_code("abc@123").is_err()); // special char
    }

    #[test]
    fn test_validate_short_code_accepts_hyphens() {
        assert!(validate_short_code("abc-123").is_ok());
        assert!(validate_short_code("my-link").is_ok());
        assert!(validate_short_code("ciccio-veEIoZ6").is_ok());
        assert!(validate_short_code("a-b-c").is_ok());
    }

    #[test]
    fn test_validate_short_code_rejects_leading_trailing_hyphen() {
        assert!(validate_short_code("-abc").is_err()); // leading hyphen
        assert!(validate_short_code("abc-").is_err()); // trailing hyphen
        assert!(validate_short_code("-abc-").is_err()); // both
    }

    #[test]
    fn test_validate_short_code_rejects_reserved_words() {
        assert!(validate_short_code("api").is_err());
        assert!(validate_short_code("API").is_err()); // case insensitive
        assert!(validate_short_code("auth").is_err());
        assert!(validate_short_code("login").is_err());
        assert!(validate_short_code("logout").is_err());
        assert!(validate_short_code("dashboard").is_err());
        assert!(validate_short_code("admin").is_err());
        assert!(validate_short_code("static").is_err());
        assert!(validate_short_code("assets").is_err());
        assert!(validate_short_code("docs").is_err());
        assert!(validate_short_code("about").is_err());
        assert!(validate_short_code("help").is_err());
    }

    #[test]
    fn test_validate_short_code_reserved_case_insensitive() {
        // Test that reserved words are blocked regardless of case
        assert!(validate_short_code("Api").is_err());
        assert!(validate_short_code("aDmIn").is_err());
        assert!(validate_short_code("LOGIN").is_err());
    }

    #[test]
    fn test_validate_short_code_accepts_slashes() {
        assert!(validate_short_code("abc/123").is_ok());
        assert!(validate_short_code("company/promo").is_ok());
        assert!(validate_short_code("acme/corp/2024").is_ok());
        assert!(validate_short_code("my-link/promo-code").is_ok());
    }

    #[test]
    fn test_validate_short_code_rejects_leading_trailing_slash() {
        assert!(validate_short_code("/abc").is_err()); // leading slash
        assert!(validate_short_code("abc/").is_err()); // trailing slash
        assert!(validate_short_code("/abc/").is_err()); // both
    }

    #[test]
    fn test_validate_short_code_rejects_consecutive_slashes() {
        assert!(validate_short_code("abc//123").is_err()); // consecutive slashes
        assert!(validate_short_code("a//b//c").is_err()); // multiple consecutive
    }

    #[test]
    fn test_validate_short_code_rejects_too_many_segments() {
        assert!(validate_short_code("a/b/c/d").is_err()); // 4 segments
        assert!(validate_short_code("one/two/three/four").is_err()); // 4 segments with names
    }

    #[test]
    fn test_validate_short_code_rejects_invalid_segments() {
        assert!(validate_short_code("a//b").is_err()); // empty segment
        assert!(validate_short_code("abc/").is_err()); // empty trailing segment
        assert!(validate_short_code("/abc").is_err()); // empty leading segment
    }

    #[test]
    fn test_validate_short_code_rejects_segment_too_long() {
        let long_segment = "a".repeat(51); // 51 chars
        assert!(validate_short_code(&format!("{}/short", long_segment)).is_err());
        assert!(validate_short_code(&format!("short/{}", long_segment)).is_err());
    }

    #[test]
    fn test_validate_short_code_rejects_segment_with_leading_trailing_hyphen() {
        assert!(validate_short_code("-abc/123").is_err()); // leading hyphen in segment
        assert!(validate_short_code("abc-/123").is_err()); // trailing hyphen in segment
        assert!(validate_short_code("123/-abc").is_err()); // leading hyphen in second segment
        assert!(validate_short_code("123/abc-").is_err()); // trailing hyphen in second segment
    }

    #[test]
    fn test_validate_short_code_rejects_reserved_segments() {
        assert!(validate_short_code("api/promo").is_err()); // api is reserved
        assert!(validate_short_code("company/auth").is_err()); // auth is reserved
        assert!(validate_short_code("dashboard/2024").is_err()); // dashboard is reserved
        assert!(validate_short_code("promo/admin").is_err()); // admin is reserved
        assert!(validate_short_code("my-api/2024").is_ok()); // my-api is not reserved
    }

    #[test]
    fn test_validate_short_code_accepts_valid_segments_with_reserved_words() {
        // Should accept when reserved words are part of longer segments
        assert!(validate_short_code("apiary/promo").is_ok());
        assert!(validate_short_code("authenticate/2024").is_ok());
        assert!(validate_short_code("dashboarding/abc").is_ok());
    }

    // Tag Normalization Tests
    #[test]
    fn test_normalize_tag_trims_whitespace() {
        assert_eq!(normalize_tag("  hello  "), Some("hello".to_string()));
        assert_eq!(normalize_tag("hello"), Some("hello".to_string()));
        assert_eq!(
            normalize_tag("  hello world  "),
            Some("hello world".to_string())
        );
    }

    #[test]
    fn test_normalize_tag_collapses_internal_spaces() {
        assert_eq!(
            normalize_tag("hello   world"),
            Some("hello world".to_string())
        );
        assert_eq!(normalize_tag("a    b    c"), Some("a b c".to_string()));
        assert_eq!(
            normalize_tag("  hello   world  "),
            Some("hello world".to_string())
        );
    }

    #[test]
    fn test_normalize_tag_max_length_50() {
        let exactly_50 = "a".repeat(50);
        assert_eq!(normalize_tag(&exactly_50), Some(exactly_50));

        let too_long = "a".repeat(51);
        assert_eq!(normalize_tag(&too_long), None);
    }

    #[test]
    fn test_normalize_tag_rejects_empty() {
        assert_eq!(normalize_tag(""), None);
    }

    #[test]
    fn test_normalize_tag_rejects_only_whitespace() {
        assert_eq!(normalize_tag("   "), None);
        assert_eq!(normalize_tag("  \t\n  "), None);
        assert_eq!(normalize_tag("     "), None);
    }

    #[test]
    fn test_normalize_tag_preserves_single_spaces() {
        assert_eq!(
            normalize_tag("hello world"),
            Some("hello world".to_string())
        );
        assert_eq!(
            normalize_tag("one two three"),
            Some("one two three".to_string())
        );
    }

    #[test]
    fn test_normalize_tag_handles_unicode() {
        // Unicode characters should be preserved
        assert_eq!(normalize_tag("café"), Some("café".to_string()));
        assert_eq!(normalize_tag("日本語"), Some("日本語".to_string()));
        assert_eq!(normalize_tag("emoji 🎉"), Some("emoji 🎉".to_string()));
    }

    #[test]
    fn test_normalize_tag_handles_mixed_whitespace() {
        // Mixed whitespace types should be normalized to single space
        assert_eq!(
            normalize_tag("hello\t\t\tworld"),
            Some("hello world".to_string())
        );
        assert_eq!(
            normalize_tag("hello\n\nworld"),
            Some("hello world".to_string())
        );
    }
}
