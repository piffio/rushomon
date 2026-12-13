use url::Url;

/// A fixed literal origin extracted from the beginning of a redirect template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedTemplateOrigin {
    scheme: String,
    host: String,
    port: u16,
}

impl FixedTemplateOrigin {
    fn from_url(url: &Url) -> Option<Self> {
        Some(Self {
            scheme: url.scheme().to_ascii_lowercase(),
            host: normalized_host(url)?,
            port: url.port_or_known_default()?,
        })
    }

    fn matches_url(&self, url: &Url) -> bool {
        self.scheme == url.scheme().to_ascii_lowercase()
            && normalized_host(url).is_some_and(|host| self.host == host)
            && Some(self.port) == url.port_or_known_default()
    }
}

fn normalized_host(url: &Url) -> Option<String> {
    url.host_str()
        .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
        .filter(|host| !host.is_empty())
}

/// Extract the fixed literal origin from a template using the conservative
/// instance policy for redirect templates.
///
/// The template must start with `http://` or `https://`, and the authority
/// must end before the first template delimiter. End of input is also a valid
/// authority terminator for a static template with no path, query, or tags.
#[must_use]
pub fn extract_fixed_template_origin(source: &str) -> Option<FixedTemplateOrigin> {
    let scheme_len = if source
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
    {
        8
    } else if source
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
    {
        7
    } else {
        return None;
    };

    let first_delimiter = ["{{", "{%", "{#"]
        .iter()
        .filter_map(|delimiter| source.find(delimiter))
        .min()
        .unwrap_or(source.len());
    let authority_search = &source[scheme_len..];
    let authority_len = authority_search
        .find(['/', '?', '#'])
        .unwrap_or(authority_search.len());
    let authority_end = scheme_len + authority_len;

    if authority_len == 0 || first_delimiter < authority_end {
        return None;
    }

    let origin_source = &source[..authority_end];
    let parsed = Url::parse(origin_source).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }

    FixedTemplateOrigin::from_url(&parsed)
}

/// Return true when the final URL has the same effective origin as the template.
///
/// Host comparison is case-insensitive and ignores trailing root-domain dots;
/// ports are compared after applying scheme defaults.
#[must_use]
pub fn fixed_template_origin_matches(source: &str, final_url: &Url) -> bool {
    extract_fixed_template_origin(source).is_some_and(|origin| origin.matches_url(final_url))
}

/// Validate that a template has a fixed literal origin when dynamic template
/// hosts are disabled for the instance.
///
/// # Errors
///
/// Returns an error when dynamic hosts are disabled and the template does not
/// start with a fixed literal HTTP or HTTPS origin.
pub fn validate_template_host_policy(
    source: &str,
    dynamic_hosts_enabled: bool,
) -> Result<(), String> {
    if dynamic_hosts_enabled || extract_fixed_template_origin(source).is_some() {
        Ok(())
    } else {
        Err(
            "Template destinations must start with a fixed absolute HTTP or HTTPS origin because dynamic template hosts are disabled on this instance"
                .to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_fixed_origin(source: &str) {
        assert!(
            extract_fixed_template_origin(source).is_some(),
            "expected fixed origin: {source}"
        );
    }

    fn assert_not_fixed_origin(source: &str) {
        assert!(
            extract_fixed_template_origin(source).is_none(),
            "expected no fixed origin: {source}"
        );
    }

    #[test]
    fn extracts_static_template_origins() {
        for source in [
            "https://example.com",
            "https://example.com/",
            "http://example.com/path",
            "https://example.com?campaign=spring",
            "https://example.com#fragment",
        ] {
            assert_fixed_origin(source);
        }
    }

    #[test]
    fn accepts_expressions_after_authority_termination() {
        for source in [
            "https://example.com/{{ request.query.q | urlencode }}",
            "https://example.com/search?q={{ request.query.q | urlencode }}",
            "https://example.com?campaign={{ request.query.c | urlencode }}",
            "https://example.com#{{ request.query.fragment | urlencode }}",
        ] {
            assert_fixed_origin(source);
        }
    }

    #[test]
    fn rejects_dynamic_or_unterminated_authorities() {
        for source in [
            "{{ request.query.target }}",
            "https://{{ request.query.host }}/landing",
            "https://example.com{{ request.query.suffix }}",
            "{% if true %}https://example.com/{% endif %}",
            "{# comment #}https://example.com/",
            " https://example.com/",
            "éhttps://example.com/",
            "https:///path",
            "ftp://example.com/",
        ] {
            assert_not_fixed_origin(source);
        }
    }

    #[test]
    fn origin_matching_normalizes_case_ports_and_trailing_dots() {
        let final_url = Url::parse("https://EXAMPLE.com./path").unwrap();
        assert!(fixed_template_origin_matches(
            "HTTPS://example.com:443/",
            &final_url
        ));

        let explicit_port = Url::parse("https://example.com:8443/path").unwrap();
        assert!(fixed_template_origin_matches(
            "https://example.com:8443/",
            &explicit_port
        ));
        assert!(!fixed_template_origin_matches(
            "https://example.com/",
            &explicit_port
        ));
    }

    #[test]
    fn origin_matching_supports_ipv4_and_ipv6() {
        let ipv4 = Url::parse("http://127.0.0.1:8080/path").unwrap();
        assert!(fixed_template_origin_matches(
            "http://127.0.0.1:8080/",
            &ipv4
        ));

        let ipv6 = Url::parse("https://[2001:db8::1]/path").unwrap();
        assert!(fixed_template_origin_matches(
            "https://[2001:db8::1]/",
            &ipv6
        ));
    }

    #[test]
    fn policy_validation_depends_on_instance_setting() {
        let dynamic = "https://{{ request.query.host }}/landing";
        assert!(validate_template_host_policy(dynamic, false).is_err());
        assert_eq!(validate_template_host_policy(dynamic, true), Ok(()));

        let fixed = "https://example.com/{{ request.query.q | urlencode }}";
        assert_eq!(validate_template_host_policy(fixed, false), Ok(()));
    }
}
