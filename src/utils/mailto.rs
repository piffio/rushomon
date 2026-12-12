//! Helpers for `mailto:` destination links.
//!
//! `mailto:` destinations are handled differently from http(s) links: a plain
//! `Location: mailto:…` redirect is unreliable across browsers and in-app
//! webviews, so the redirect handler serves a small HTML interstitial that
//! opens the visitor's mail client (see [`render_mailto_interstitial`]). This
//! module owns all mailto-specific parsing, validation, and rendering so the
//! logic stays in one place.

use std::collections::HashSet;
use url::Url;

/// Structural validation of a parsed `mailto:` URL (RFC 6068).
///
/// The recipient is optional — `mailto:?subject=…` is valid and opens a
/// blank-recipient compose window (some workflows want this) — but any address
/// that is provided (in the path or a `to`/`cc`/`bcc` param) must be
/// well-formed. Query params are restricted to an allowlist of `subject`,
/// `body`, `to`, `cc`, and `bcc`; this closes off RFC 6068's arbitrary header
/// fields (e.g. `in-reply-to`, `reply-to`), which mail clients mostly ignore
/// but which could otherwise be used to smuggle surprising headers. Fields
/// that may occur only once are rejected when duplicated. A destination with
/// no recipient and no non-empty subject/body is rejected.
///
/// # Errors
///
/// Returns an error if an address or parameter is invalid.
pub fn validate_mailto(url: &Url) -> Result<(), String> {
    // For the mailto scheme, the (comma-separated) address list lives in the path.
    let path = decoded_path(url);
    let path = path.trim();
    let mut has_content = if path.is_empty() {
        false
    } else {
        validate_address_list(path)?;
        true
    };

    let mut seen_headers = HashSet::new();
    for (key, value) in mailto_query_pairs(url) {
        let key_lower = key.to_ascii_lowercase();
        if !seen_headers.insert(key_lower.clone()) {
            return Err(format!(
                "Duplicate mailto parameter '{key_lower}'. Each parameter may appear at most once"
            ));
        }

        match key_lower.as_str() {
            "subject" | "body" => {
                if !value.trim().is_empty() {
                    has_content = true;
                }
            }
            "to" | "cc" | "bcc" => {
                validate_address_list(&value)?;
                has_content = true;
            }
            other => {
                return Err(format!(
                    "Unsupported mailto parameter '{other}'. Only subject, body, to, cc, and bcc are allowed"
                ));
            }
        }
    }

    // Reject a bare `mailto:` as well as forms whose only headers are empty —
    // a destination with no recipient and no meaningful content is almost
    // certainly a mistake.
    if !has_content {
        return Err("mailto link must include a recipient, subject, or body".to_string());
    }

    Ok(())
}

/// Decode one percent-encoded mailto component. Unlike form-url-encoded query
/// parsing, RFC 6068 treats `+` as an ordinary character rather than a space.
fn decode_component(raw: &str) -> String {
    urlencoding::decode(raw).map_or_else(|_| raw.to_string(), std::borrow::Cow::into_owned)
}

/// The percent-decoded path of a `mailto:` URL. `Url::path()` returns the raw
/// (still-encoded) form for non-special schemes, so an address like
/// `test%40example.com` (RFC 6068 permits encoding `@`) must be decoded before
/// validation, display, or domain extraction.
fn decoded_path(url: &Url) -> String {
    decode_component(url.path())
}

/// Percent-decoded mailto query pairs in their original order.
///
/// `Url::query_pairs()` uses form-url-encoded semantics and converts `+` to a
/// space. RFC 6068 uses ordinary percent-encoding instead, so mailto queries
/// must be split manually to preserve a literal plus sign. Keys are decoded as
/// well so `%73ubject` is recognized as `subject`.
pub(crate) fn mailto_query_pairs(url: &Url) -> Vec<(String, String)> {
    url.query().map_or_else(Vec::new, |query| {
        query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (decode_component(key), decode_component(value))
            })
            .collect()
    })
}

/// Split a comma-separated address list, trimming whitespace and omitting
/// empty entries.
fn split_address_list(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|addr| !addr.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Validate a comma-separated list of email addresses. Empty entries are
/// skipped; the list as a whole must contain at least one address.
fn validate_address_list(list: &str) -> Result<(), String> {
    let addresses = split_address_list(list);
    if addresses.is_empty() {
        return Err("mailto link recipient list is empty".to_string());
    }

    for addr in addresses {
        if !is_plausible_email(&addr) {
            return Err(format!("Invalid email address in mailto link: '{addr}'"));
        }
    }
    Ok(())
}

/// Lightweight structural check for a single email address. Deliberately not a
/// full RFC 5322 parser — just enough to reject obvious garbage: exactly one
/// `@`, non-empty local part, and a dotted domain with no whitespace.
fn is_plausible_email(addr: &str) -> bool {
    if addr.is_empty() || addr.chars().any(char::is_whitespace) {
        return false;
    }
    if addr.matches('@').count() != 1 {
        return false;
    }
    let Some((local, domain)) = addr.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() {
        return false;
    }
    // Domain must be dotted with non-empty leading/trailing labels.
    domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

/// Recipients encoded in the mailto path.
fn path_recipients(url: &Url) -> Vec<String> {
    split_address_list(decoded_path(url).trim())
}

/// Recipients from one query field, matched case-insensitively.
fn query_recipients(url: &Url, key: &str) -> Vec<String> {
    mailto_query_pairs(url)
        .iter()
        .filter(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
        .flat_map(|(_, value)| split_address_list(value))
        .collect()
}

/// Recipients shown in the mail client's To field: the RFC 6068 path recipient
/// list plus recipients supplied through the `to` query field.
fn to_recipients(url: &Url) -> Vec<String> {
    path_recipients(url)
        .into_iter()
        .chain(query_recipients(url, "to"))
        .collect()
}

fn cc_recipients(url: &Url) -> Vec<String> {
    query_recipients(url, "cc")
}

fn bcc_recipients(url: &Url) -> Vec<String> {
    query_recipients(url, "bcc")
}

/// Unique lowercased domains of every mail recipient in To/Cc/Bcc order.
///
/// Used for domain-based blacklist matching. `Url::host_str()` is `None` for
/// mailto (addresses live in the path/query), so callers need this instead.
#[must_use]
pub fn recipient_domains(url: &Url) -> Vec<String> {
    let mut domains: Vec<String> = Vec::new();
    let recipients = to_recipients(url)
        .into_iter()
        .chain(cc_recipients(url))
        .chain(bcc_recipients(url));

    for recipient in recipients {
        if let Some((_, domain)) = recipient.split_once('@') {
            let domain = domain.trim().to_ascii_lowercase();
            if !domain.is_empty() && !domains.contains(&domain) {
                domains.push(domain);
            }
        }
    }
    domains
}

/// Extract the first recipient domain of a `mailto:` URL, lowercased.
///
/// This is the single-domain representation used when a caller must store one
/// domain value. Runtime blacklist enforcement uses [`recipient_domains`] so
/// later recipients cannot bypass a rule.
#[must_use]
pub fn primary_domain(url: &Url) -> Option<String> {
    recipient_domains(url).into_iter().next()
}

const HEX_UPPERCASE: &[u8; 16] = b"0123456789ABCDEF";

/// Percent-encode using RFC 3986 unreserved characters and uppercase hex.
/// This intentionally differs from form encoding: spaces are `%20` and `+`
/// is percent-encoded rather than carrying a special meaning.
fn encode_mailto_component(decoded: &str) -> String {
    let mut out = String::with_capacity(decoded.len());
    for byte in decoded.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(*byte));
            }
            _ => {
                out.push('%');
                out.push(char::from(HEX_UPPERCASE[usize::from(byte >> 4)]));
                out.push(char::from(HEX_UPPERCASE[usize::from(byte & 0x0f)]));
            }
        }
    }
    out
}

/// Canonicalize recipient addresses for exact blacklist comparison. Recipient
/// order is not semantically meaningful, and domains are case-insensitive;
/// local parts remain case-sensitive because RFC 5321 does not require them
/// to be case-insensitive.
fn canonicalize_recipients(recipients: Vec<String>) -> Vec<String> {
    let mut canonical: Vec<String> = recipients
        .into_iter()
        .map(|recipient| {
            recipient.split_once('@').map_or_else(
                || recipient.clone(),
                |(local, domain)| format!("{}@{}", local, domain.to_ascii_lowercase()),
            )
        })
        .collect();
    canonical.sort();
    canonical.dedup();
    canonical
}

fn canonicalize_recipient_list(raw: &str) -> String {
    canonicalize_recipients(split_address_list(raw)).join(",")
}

/// Canonicalize obvious equivalent `mailto:` forms for exact blacklist matching.
///
/// The result is an internal comparison key rather than a user-facing URL. It
/// canonicalizes percent-encoding, recipient-domain case, recipient ordering,
/// header-name case, and query ordering. Path recipients and `to` recipients
/// are merged because both contribute to the same To field. Subject/body text
/// and recipient local parts remain case-sensitive.
pub(crate) fn canonicalize_mailto_for_blacklist(url: &Url) -> String {
    let recipients = canonicalize_recipients(to_recipients(url));
    let mut canonical = String::from("mailto:");
    canonical.push_str(
        &recipients
            .iter()
            .map(|recipient| encode_mailto_component(recipient))
            .collect::<Vec<_>>()
            .join(","),
    );

    let mut fields: Vec<(String, String)> = Vec::new();
    for (key, value) in mailto_query_pairs(url) {
        let key = key.to_ascii_lowercase();
        // `to` recipients have already been merged into the canonical path.
        if key == "to" {
            continue;
        }

        let value = if key == "cc" || key == "bcc" {
            canonicalize_recipient_list(&value)
        } else {
            value
        };
        fields.push((key, value));
    }

    fields.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if !fields.is_empty() {
        canonical.push('?');
        canonical.push_str(
            &fields
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{}={}",
                        encode_mailto_component(key),
                        encode_mailto_component(value)
                    )
                })
                .collect::<Vec<_>>()
                .join("&"),
        );
    }

    canonical
}

/// Format a recipient list for display, omitting an empty row altogether.
fn display_list(addresses: &[String]) -> Option<String> {
    if addresses.is_empty() {
        None
    } else {
        Some(addresses.join(", "))
    }
}

/// A human-readable To recipient list for display on the interstitial.
fn recipients_display(url: &Url) -> Option<String> {
    display_list(&to_recipients(url))
}

/// The first non-empty value of a query param, matched case-insensitively.
/// Query parsing preserves a literal `+` as required by RFC 6068.
fn get_query_value(url: &Url, key: &str) -> Option<String> {
    mailto_query_pairs(url)
        .into_iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Render one `<div class="row">` for the preview card, or an empty string
/// if the value is absent — keeping the card free of blank rows.
fn preview_row(label: &str, value: Option<String>) -> String {
    value.map_or_else(String::new, |v| {
        format!(
            "<div class=\"row\"><span class=\"label\">{}</span><span class=\"value\">{}</span></div>\n",
            escape_html(label),
            escape_html(&v)
        )
    })
}

/// Like [`preview_row`], but preserves line breaks in the value (the message
/// body is the only multi-line field shown).
fn preview_row_multiline(label: &str, value: Option<String>) -> String {
    value.map_or_else(String::new, |v| {
        format!(
            "<div class=\"row\"><span class=\"label\">{}</span><span class=\"value value-multiline\">{}</span></div>\n",
            escape_html(label),
            escape_html(&v)
        )
    })
}

/// The HTML skeleton for the interstitial, kept in a sibling `.html` file for
/// readability (real syntax highlighting, no `format!` brace-doubling). The
/// `<!--HREF-->`, `<!--ROWS-->`, and `<!--JS-->` comment tokens are filled in
/// at render time. Comment tokens are collision-safe: every substituted value
/// is HTML- or JS-escaped and so cannot contain a literal `<`, meaning no
/// substitution can reintroduce a token regardless of replacement order.
const INTERSTITIAL_TEMPLATE: &str = include_str!("mailto_interstitial.html");

/// Render the HTML interstitial that opens the visitor's mail client for a
/// `mailto:` destination.
///
/// Navigates via JS after a short delay, with a delayed `meta refresh` fallback
/// inside `noscript` for no-JS clients. The page also shows a read-only preview
/// card (To/Cc/Bcc/Subject/Body as plain label:value rows, not input-styled
/// boxes, so it doesn't read as an editable form) plus a single "Open Email
/// App" button — both so the visitor
/// can see where they're being sent before their mail client opens, and so
/// there's an unambiguous action to take if it doesn't open automatically.
///
/// The mailto URL and its parts are embedded in three sink contexts — HTML
/// attributes (`href`, `meta refresh`), HTML text, and a JS string literal —
/// and are escaped independently for each. `url.as_str()` is already
/// percent-encoded by the `url` crate, but we escape again as defense in
/// depth.
#[must_use]
pub fn render_mailto_interstitial(url: &Url) -> String {
    let href = escape_html(url.as_str());
    let js = escape_js(url.as_str());

    // Field order mirrors the compose form: To, Cc/Bcc, Subject, Body.
    let mut rows = String::new();
    rows.push_str(&preview_row("To", recipients_display(url)));
    rows.push_str(&preview_row("Cc", display_list(&cc_recipients(url))));
    rows.push_str(&preview_row("Bcc", display_list(&bcc_recipients(url))));
    rows.push_str(&preview_row("Subject", get_query_value(url, "subject")));
    rows.push_str(&preview_row_multiline("Body", get_query_value(url, "body")));

    INTERSTITIAL_TEMPLATE
        .replace("<!--ROWS-->", &rows)
        .replace("<!--HREF-->", &href)
        .replace("<!--JS-->", &js)
}

/// Escape for HTML text and double-quoted attribute contexts.
fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escape for inclusion inside a double-quoted JavaScript string literal.
/// `<`/`>`/`&` are escaped as hex to make a `</script>` breakout impossible.
fn escape_js(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str("\\x3C"),
            '>' => out.push_str("\\x3E"),
            '&' => out.push_str("\\x26"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Url {
        Url::parse(s).expect("valid url")
    }

    #[test]
    fn accepts_simple_address() {
        assert!(validate_mailto(&parse("mailto:user@example.com")).is_ok());
    }

    #[test]
    fn accepts_subject_body_cc_bcc() {
        let u = parse(
            "mailto:user@example.com?subject=Hi&body=There&cc=c@example.com&bcc=b@example.com",
        );
        assert!(validate_mailto(&u).is_ok());
    }

    #[test]
    fn accepts_multiple_recipients() {
        assert!(validate_mailto(&parse("mailto:a@example.com,b@example.com")).is_ok());
    }

    #[test]
    fn accepts_percent_encoded_addresses() {
        // RFC 6068 permits percent-encoding `@` in the address; Url::path()
        // returns it still encoded. Regression: the create API 400'd on this.
        let u = parse(
            "mailto:test%40example.com,test2%40example.com?subject=Subject%20test&body=Body%20of%20message",
        );
        assert!(validate_mailto(&u).is_ok());
        assert_eq!(
            primary_domain(&u).as_deref(),
            Some("example.com"),
            "domain extraction must see the decoded address"
        );
        let html = render_mailto_interstitial(&u);
        assert!(
            html.contains("test@example.com"),
            "interstitial must display the decoded address"
        );
    }

    #[test]
    fn accepts_recipient_via_to_param() {
        assert!(validate_mailto(&parse("mailto:?to=a@example.com&subject=Hi")).is_ok());
    }

    #[test]
    fn accepts_no_recipient_with_headers() {
        // The recipient is optional as long as there's some content.
        assert!(validate_mailto(&parse("mailto:?subject=Hi")).is_ok());
        assert!(validate_mailto(&parse("mailto:?body=Just%20a%20body")).is_ok());
        assert!(validate_mailto(&parse("mailto:?cc=c@example.com")).is_ok());
    }

    #[test]
    fn rejects_empty_mailto() {
        // A bare mailto with no recipient and no headers is still rejected.
        assert!(validate_mailto(&parse("mailto:")).is_err());
    }

    #[test]
    fn rejects_bad_address() {
        assert!(validate_mailto(&parse("mailto:not-an-email")).is_err());
        assert!(validate_mailto(&parse("mailto:missing@domain")).is_err());
        assert!(validate_mailto(&parse("mailto:a@b.com,broken")).is_err());
    }

    #[test]
    fn rejects_disallowed_params() {
        // reply-to / arbitrary headers must be rejected (RFC 6068 header smuggling).
        assert!(validate_mailto(&parse("mailto:a@b.com?reply-to=evil@x.com")).is_err());
        assert!(validate_mailto(&parse("mailto:a@b.com?from=spoof@x.com")).is_err());
    }

    #[test]
    fn rejects_bad_cc_bcc() {
        assert!(validate_mailto(&parse("mailto:a@b.com?cc=garbage")).is_err());
    }

    #[test]
    fn merges_path_and_to_recipients() {
        let u = parse("mailto:path@example.com?to=query@example.com");
        assert_eq!(
            to_recipients(&u),
            vec![
                "path@example.com".to_string(),
                "query@example.com".to_string()
            ]
        );

        let html = render_mailto_interstitial(&u);
        assert!(html.contains("path@example.com, query@example.com"));
    }

    #[test]
    fn recipient_domains_cover_all_recipient_fields() {
        let u = parse(
            "mailto:a@path.example,b%40encoded.example?to=c@to.example&cc=d@cc.example&bcc=e@bcc.example",
        );
        assert_eq!(
            recipient_domains(&u),
            vec![
                "path.example".to_string(),
                "encoded.example".to_string(),
                "to.example".to_string(),
                "cc.example".to_string(),
                "bcc.example".to_string(),
            ]
        );
    }

    #[test]
    fn rejects_duplicate_singleton_headers() {
        assert!(validate_mailto(&parse("mailto:a@example.com?subject=Hi&subject=Again")).is_err());
        assert!(validate_mailto(&parse("mailto:a@example.com?subject=Hi&SUBJECT=Again")).is_err());
        assert!(
            validate_mailto(&parse("mailto:a@example.com?%73ubject=Hi&subject=Again")).is_err()
        );
        assert!(
            validate_mailto(&parse(
                "mailto:a@example.com?to=b@example.com&to=c@example.com"
            ))
            .is_err()
        );
        assert!(
            validate_mailto(&parse(
                "mailto:a@example.com?cc=b@example.com&cc=c@example.com"
            ))
            .is_err()
        );
    }

    #[test]
    fn literal_plus_is_not_decoded_as_space() {
        let u = parse("mailto:a@example.com?subject=C++%20tips&body=one+two%20three");
        assert!(validate_mailto(&u).is_ok());
        assert_eq!(get_query_value(&u, "subject").as_deref(), Some("C++ tips"));
        assert_eq!(
            get_query_value(&u, "body").as_deref(),
            Some("one+two three")
        );
    }

    #[test]
    fn percent_encoded_parameter_names_are_recognized() {
        let u = parse("mailto:a@example.com?%73ubject=Hello");
        assert!(validate_mailto(&u).is_ok());
        assert_eq!(get_query_value(&u, "subject").as_deref(), Some("Hello"));
    }

    #[test]
    fn rejects_empty_header_only_content() {
        assert!(validate_mailto(&parse("mailto:?")).is_err());
        assert!(validate_mailto(&parse("mailto:?subject=")).is_err());
        assert!(validate_mailto(&parse("mailto:?body=%20")).is_err());
    }

    #[test]
    fn interstitial_omits_blank_to_row() {
        let html = render_mailto_interstitial(&parse("mailto:?subject=Hi"));
        assert!(!html.contains(">To<"));
        assert!(html.contains(">Subject<"));
        assert!(html.contains("Hi"));
    }

    #[test]
    fn primary_domain_from_path_and_to() {
        assert_eq!(
            primary_domain(&parse("mailto:User@Example.COM")).as_deref(),
            Some("example.com")
        );
        assert_eq!(
            primary_domain(&parse("mailto:?to=x@spam.example")).as_deref(),
            Some("spam.example")
        );
    }

    #[test]
    fn interstitial_contains_redirect_and_address() {
        let html = render_mailto_interstitial(&parse("mailto:user@example.com?subject=Hi"));
        // Substring checks stay tolerant of template whitespace (the .html is
        // Prettier-formatted, so exact spacing around tokens can change).
        assert!(html.contains("setTimeout(function () {"));
        assert!(html.contains("}, 3000);"));
        assert_eq!(html.matches("window.location.href").count(), 1);
        assert!(html.contains("content=\"4;url="));
        assert!(!html.contains("content=\"0;url="));
        assert!(html.contains("<noscript>"));
        assert!(html.contains("Open Email App"));
        assert!(html.contains("Your email app will open in a few seconds"));
        assert!(html.contains("user@example.com"));
    }

    #[test]
    fn interstitial_shows_preview_rows() {
        let html = render_mailto_interstitial(&parse(
            "mailto:user@example.com?subject=Hello&body=Line%20one%0ALine%20two&cc=cc@example.com&bcc=bcc@example.com",
        ));
        assert!(html.contains(">To<"));
        assert!(html.contains(">Cc<"));
        assert!(html.contains(">Bcc<"));
        assert!(html.contains(">Subject<"));
        assert!(html.contains(">Body<"));
        assert!(html.contains("Hello"));
        assert!(html.contains("cc@example.com"));
        assert!(html.contains("bcc@example.com"));
        assert!(html.contains("Line one\nLine two"));
        assert!(html.contains("Open Email App"));

        // Field order in the card mirrors the compose form: To, Cc, Bcc, Subject, Body.
        let to_pos = html.find(">To<").unwrap();
        let cc_pos = html.find(">Cc<").unwrap();
        let bcc_pos = html.find(">Bcc<").unwrap();
        let subject_pos = html.find(">Subject<").unwrap();
        let body_pos = html.find(">Body<").unwrap();
        assert!(to_pos < cc_pos);
        assert!(cc_pos < bcc_pos);
        assert!(bcc_pos < subject_pos);
        assert!(subject_pos < body_pos);
    }

    #[test]
    fn interstitial_omits_absent_rows() {
        // No subject/body/cc/bcc supplied: those rows must not render at all.
        let html = render_mailto_interstitial(&parse("mailto:user@example.com"));
        assert!(!html.contains(">Subject<"));
        assert!(!html.contains(">Body<"));
        assert!(!html.contains(">Cc<"));
        assert!(!html.contains(">Bcc<"));
    }

    #[test]
    fn interstitial_escapes_injection_attempts() {
        // A crafted subject that tries to break out of the JS string / HTML.
        let u = parse("mailto:user@example.com?subject=x\"</script><script>alert(1)</script>");
        let html = render_mailto_interstitial(&u);
        // No raw closing script tag other than our own single trailing one.
        assert_eq!(html.matches("</script>").count(), 1);
        // No unescaped injected opening tag.
        assert!(!html.contains("<script>alert(1)"));
    }

    #[test]
    fn escape_js_neutralizes_script_close() {
        let out = escape_js("</script>");
        assert!(!out.contains("</script>"));
        assert!(out.contains("\\x3C"));
    }

    #[test]
    fn escape_html_neutralizes_tags_and_quotes() {
        let out = escape_html("\"><img src=x onerror=alert(1)>");
        assert!(!out.contains('<'));
        assert!(!out.contains('>'));
        assert!(!out.contains('"'));
    }
}
