use crate::kv;
use crate::middleware::{RateLimitConfig, RateLimiter, is_kv_rate_limiting_enabled};
use crate::models::{AnalyticsEvent, Tier, link::LinkStatus};
use crate::repositories::{CustomDomainRepository, LinkRepository, TemplateRedirectPolicy};
use crate::utils::device::{DeviceType, detect_device};
use crate::utils::{
    TemplateContext, fixed_template_origin_matches, get_client_ip, get_frontend_url, hash_ip,
    now_timestamp, render_redirect_template, validate_http_url,
};
use chrono::TimeZone;
use std::future::Future;
use std::pin::Pin;
use worker::d1::D1Database;
use worker::{Env, Headers, Request, Response, Result, RouteContext, Url, console_log};

/// Determine if the request is on a custom domain by comparing the request host
/// to the configured `SHORT_DOMAIN`. Returns Some(hostname) if it's a custom domain,
/// or None if it's the default short domain.
fn get_custom_host(req: &Request, env: &Env) -> Option<String> {
    let short_domain = env.var("SHORT_DOMAIN").ok().map(|v| v.to_string());
    let request_host = req
        .url()
        .ok()
        .and_then(|u| u.host_str().map(std::string::ToString::to_string));

    match (short_domain, request_host) {
        (Some(sd), Some(rh)) if sd != rh => {
            // Never treat localhost / loopback addresses as custom domains
            if rh == "localhost" || rh == "127.0.0.1" || rh.starts_with("localhost:") {
                None
            } else {
                Some(rh)
            }
        }
        _ => None,
    }
}

/// Result of a redirect operation, containing the response and optional deferred analytics work.
pub struct RedirectResult {
    pub response: Response,
    /// Optional future for analytics logging, to be executed via `ctx.wait_until()`.
    pub analytics_future: Option<Pin<Box<dyn Future<Output = ()> + 'static>>>,
}

/// Sync a link's KV mapping from its D1 state.
pub async fn sync_link_mapping_from_link(
    db: &D1Database,
    kv_store: &worker::kv::KvStore,
    link: &crate::models::Link,
) -> Result<()> {
    LinkRepository::new()
        .sync_kv_from_link(db, kv_store, link)
        .await
}

/// Handle public short code redirects: `GET /{short_code}`
pub async fn handle_redirect(
    req: Request,
    ctx: RouteContext<()>,
    short_code: String,
) -> Result<RedirectResult> {
    let kv = ctx.kv("URL_MAPPINGS")?;

    let client_ip = get_client_ip(&req);
    let rate_limit_key = RateLimiter::ip_key("redirect", &client_ip);
    let rate_limit_config = RateLimitConfig::redirect();

    if let Err(err) = RateLimiter::check(
        &kv,
        &rate_limit_key,
        &rate_limit_config,
        is_kv_rate_limiting_enabled(&ctx.env),
    )
    .await
    {
        let ip_hash = hash_ip(&client_ip);
        console_log!(
            "{}",
            serde_json::json!({
                "event": "rate_limit_hit",
                "endpoint": "redirect",
                "limit_type": "ip_per_code",
                "ip_hash": ip_hash,
                "short_code": short_code,
                "level": "warn"
            })
        );
        let mut response = Response::error(err.to_error_response(), 429)?;
        if let Some(retry_after) = err.retry_after() {
            response
                .headers_mut()
                .set("Retry-After", &retry_after.to_string())?;
        }
        return Ok(RedirectResult {
            response,
            analytics_future: None,
        });
    }

    // Determine if request came via a custom domain
    let custom_host = get_custom_host(&req, &ctx.env);

    // Check if custom domain is inactive due to downgrade (Option C enforcement)
    if let Some(ref hostname) = custom_host {
        let db = ctx.env.get_binding::<D1Database>("rushomon")?;
        let repo = CustomDomainRepository::new();
        if let Some(domain) = repo.get_by_hostname(&db, hostname).await?
            && domain.status == crate::models::custom_domain::STATUS_INACTIVE_DOWNGRADE
        {
            // Domain is inactive due to downgrade - redirect to upgrade notice
            let upgrade_url = Url::parse(&format!(
                "{}/billing?downgrade_notice=1&domain={}",
                get_frontend_url(&ctx.env),
                hostname
            ))?;
            return Ok(RedirectResult {
                response: Response::redirect_with_status(upgrade_url, 302)?,
                analytics_future: None,
            });
        }
    }

    let mapping = if let Some(ref hostname) = custom_host {
        kv::links::get_link_mapping_for_domain(&kv, hostname, &short_code).await?
    } else {
        kv::get_link_mapping(&kv, &short_code).await?
    };

    let not_found_url = match &custom_host {
        Some(hostname) => Url::parse(&format!("https://{hostname}/404"))?,
        None => Url::parse(&format!("{}/404", get_frontend_url(&ctx.env)))?,
    };

    let Some(mapping) = mapping else {
        return Ok(RedirectResult {
            response: Response::redirect_with_status(not_found_url, 302)?,
            analytics_future: None,
        });
    };

    if !matches!(mapping.status, LinkStatus::Active) {
        return Ok(RedirectResult {
            response: Response::redirect_with_status(not_found_url, 302)?,
            analytics_future: None,
        });
    }

    if let Some(expires_at) = mapping.expires_at {
        let now = now_timestamp();
        if now > expires_at {
            return Ok(RedirectResult {
                response: Response::redirect_with_status(not_found_url, 302)?,
                analytics_future: None,
            });
        }
    }

    // Apply device-based routing if configured
    let effective_destination = {
        let user_agent = req.headers().get("User-Agent").ok().flatten();
        if let Some(ref ua) = user_agent {
            let device = detect_device(ua);
            match device {
                DeviceType::IOS => mapping.ios_url.as_ref().unwrap_or(&mapping.destination_url),
                DeviceType::Android => mapping
                    .android_url
                    .as_ref()
                    .unwrap_or(&mapping.destination_url),
                DeviceType::Desktop => mapping
                    .desktop_url
                    .as_ref()
                    .unwrap_or(&mapping.destination_url),
                DeviceType::Other => &mapping.destination_url,
            }
        } else {
            &mapping.destination_url
        }
    };

    let rendered_destination;
    let destination = if mapping.is_template {
        let Ok(template_context) =
            TemplateContext::from_request(&req, &short_code, custom_host.is_some())
        else {
            log_template_failure(&mapping.link_id, "request_context");
            return template_failure(not_found_url);
        };
        let rendered = match render_redirect_template(effective_destination, &template_context) {
            Ok(rendered) => rendered,
            Err(error) => {
                let category = match error {
                    crate::utils::TemplateError::OutputTooLong => "output_limit",
                    _ => "render",
                };
                log_template_failure(&mapping.link_id, category);
                return template_failure(not_found_url);
            }
        };
        let Ok(destination) = validate_http_url(&rendered) else {
            log_template_failure(&mapping.link_id, "invalid_destination");
            return template_failure(not_found_url);
        };
        rendered_destination = destination;
        rendered_destination.as_str()
    } else {
        effective_destination
    };

    let mut destination_url = Url::parse(destination)?;
    let is_mailto = destination_url.scheme() == "mailto";

    // UTM tagging and visitor query-param forwarding only make sense for
    // http(s) destinations — appending them to a mailto: URL would corrupt the
    // pre-filled compose window (subject/body live in the query string).
    if !is_mailto {
        if let Some(ref utm) = mapping.utm_params {
            let pairs: Vec<(&str, &str)> = [
                ("utm_source", utm.utm_source.as_deref()),
                ("utm_medium", utm.utm_medium.as_deref()),
                ("utm_campaign", utm.utm_campaign.as_deref()),
                ("utm_term", utm.utm_term.as_deref()),
                ("utm_content", utm.utm_content.as_deref()),
                ("utm_ref", utm.utm_ref.as_deref()),
            ]
            .into_iter()
            .filter_map(|(k, v)| v.filter(|s| !s.is_empty()).map(|s| (k, s)))
            .collect();

            if !pairs.is_empty() {
                let mut q = destination_url.query_pairs_mut();
                for (k, v) in pairs {
                    q.append_pair(k, v);
                }
            }
        }

        if mapping.forward_query_params
            && let Ok(incoming_url) = req.url()
        {
            let visitor_pairs: Vec<(String, String)> = incoming_url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            if !visitor_pairs.is_empty() {
                let mut q = destination_url.query_pairs_mut();
                for (k, v) in &visitor_pairs {
                    q.append_pair(k, v);
                }
            }
        }
    } // end !is_mailto

    if mapping.is_template {
        let Ok(db) = ctx.env.get_binding::<D1Database>("rushomon") else {
            log_template_failure(&mapping.link_id, "policy_unavailable");
            return template_failure(not_found_url);
        };
        let policy_result = LinkRepository::new()
            .get_template_redirect_policy(&db, &mapping.link_id, destination_url.as_str())
            .await;
        if let Err(category) =
            template_policy_decision(&policy_result, effective_destination, &destination_url)
        {
            log_template_failure(&mapping.link_id, category);
            return template_failure(not_found_url);
        }
    }

    let response = if is_mailto {
        // Serve an HTML interstitial that opens the visitor's mail client. A
        // plain `Location: mailto:` redirect is unreliable across browsers and
        // in-app webviews, and mail-client launches are unsafe to depend on at
        // the header level.
        let html = crate::utils::mailto::render_mailto_interstitial(&destination_url);
        let mut response = Response::from_html(html)?;
        let headers = response.headers_mut();
        let _ = headers.set("Cache-Control", "no-store, no-cache, must-revalidate");
        let _ = headers.set("X-Robots-Tag", "noindex, nofollow");
        response
    } else if mapping.is_template {
        let headers = Headers::new();
        headers.set("Location", destination_url.as_str())?;
        headers.set("Cache-Control", "private, no-store")?;
        Response::empty()?.with_status(307).with_headers(headers)
    } else {
        let redirect_status = mapping.redirect_type.parse::<u16>().unwrap_or(301);
        Response::redirect_with_status(destination_url, redirect_status)?
    };

    let referrer = req.headers().get("Referer").ok().flatten();
    let user_agent = req.headers().get("User-Agent").ok().flatten();
    let country = req.headers().get("CF-IPCountry").ok().flatten();
    let city = req.headers().get("CF-IPCity").ok().flatten();

    let db = ctx.env.get_binding::<D1Database>("rushomon")?;
    let link_id = mapping.link_id.clone();
    let now = now_timestamp();

    let analytics_future: Pin<Box<dyn Future<Output = ()> + 'static>> = Box::pin(async move {
        let repo = LinkRepository::new();
        let link = match repo.get_by_id_no_auth(&db, &link_id).await {
            Ok(Some(link)) => link,
            Ok(None) => {
                console_log!(
                    "{}",
                    serde_json::json!({
                        "event": "analytics_link_not_found",
                        "link_id": link_id,
                        "level": "warn"
                    })
                );
                return;
            }
            Err(_) => {
                return;
            }
        };

        if !matches!(link.status, LinkStatus::Active) {
            return;
        }

        let event = AnalyticsEvent {
            id: None,
            link_id: link_id.clone(),
            org_id: link.org_id,
            timestamp: now,
            referrer,
            user_agent,
            country,
            city,
        };

        let year_month = chrono::Utc
            .timestamp_opt(now, 0)
            .single()
            .map_or_default(|dt| dt.format("%Y-%m").to_string());
        if !year_month.is_empty() {
            if let Err(e) = repo
                .log_analytics_event_and_increment(&db, &event, &year_month)
                .await
            {
                console_log!(
                    "{}",
                    serde_json::json!({
                        "event": "analytics_event_failed",
                        "link_id": link_id,
                        "error": e.to_string(),
                        "level": "error"
                    })
                );
            }
        } else if let Err(e) = repo.log_analytics_event(&db, &event).await {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "analytics_event_failed",
                    "link_id": link_id,
                    "error": e.to_string(),
                    "level": "error"
                })
            );
        }
        if let Err(e) = repo.increment_click_count(&db, &link_id).await {
            console_log!(
                "{}",
                serde_json::json!({
                    "event": "click_count_failed",
                    "link_id": link_id,
                    "error": e.to_string(),
                    "level": "error"
                })
            );
        }
    });

    Ok(RedirectResult {
        response,
        analytics_future: Some(analytics_future),
    })
}

fn log_template_failure(link_id: &str, category: &str) {
    console_log!(
        "{}",
        serde_json::json!({
            "event": "template_redirect_failed",
            "link_id": link_id,
            "category": category,
            "level": "warn"
        })
    );
}

fn template_failure(not_found_url: Url) -> Result<RedirectResult> {
    Ok(RedirectResult {
        response: Response::redirect_with_status(not_found_url, 302)?,
        analytics_future: None,
    })
}

fn template_policy_decision(
    result: &Result<Option<TemplateRedirectPolicy>>,
    template_source: &str,
    final_url: &Url,
) -> std::result::Result<(), &'static str> {
    let Ok(Some(policy)) = result else {
        return Err("policy_unavailable");
    };

    if !matches!(
        Tier::from_str_value(&policy.tier),
        Some(Tier::Pro | Tier::Business | Tier::Unlimited)
    ) {
        return Err("tier");
    }
    if policy.blacklisted {
        return Err("blacklisted");
    }
    if !policy.dynamic_hosts_enabled && !fixed_template_origin_matches(template_source, final_url) {
        return Err("dynamic_host");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TemplateRedirectPolicy, template_policy_decision};
    use worker::Url;

    fn policy(dynamic_hosts_enabled: bool, blacklisted: bool) -> TemplateRedirectPolicy {
        policy_with_tier("pro", dynamic_hosts_enabled, blacklisted)
    }

    fn policy_with_tier(
        tier: &str,
        dynamic_hosts_enabled: bool,
        blacklisted: bool,
    ) -> TemplateRedirectPolicy {
        TemplateRedirectPolicy {
            tier: tier.to_string(),
            dynamic_hosts_enabled,
            blacklisted,
        }
    }

    #[test]
    fn template_policy_errors_fail_closed() {
        let final_url = Url::parse("https://example.com/").unwrap();
        assert_eq!(
            template_policy_decision(&Ok(None), "https://example.com/", &final_url),
            Err("policy_unavailable")
        );
        assert_eq!(
            template_policy_decision(
                &Err(worker::Error::RustError("unavailable".to_string())),
                "https://example.com/",
                &final_url
            ),
            Err("policy_unavailable")
        );
    }

    #[test]
    fn template_policy_rejects_tiers_below_pro() {
        let final_url = Url::parse("https://example.com/").unwrap();
        for tier in ["free", "", "unknown"] {
            assert_eq!(
                template_policy_decision(
                    &Ok(Some(policy_with_tier(tier, false, false))),
                    "https://example.com/",
                    &final_url
                ),
                Err("tier")
            );
        }

        for tier in ["pro", "business", "unlimited"] {
            assert_eq!(
                template_policy_decision(
                    &Ok(Some(policy_with_tier(tier, false, false))),
                    "https://example.com/",
                    &final_url
                ),
                Ok(())
            );
        }
    }

    #[test]
    fn template_policy_rejects_blacklisted_final_url() {
        let final_url = Url::parse("https://example.com/?utm_source=test").unwrap();
        assert_eq!(
            template_policy_decision(
                &Ok(Some(policy(false, true))),
                "https://example.com/",
                &final_url
            ),
            Err("blacklisted")
        );
    }

    #[test]
    fn template_policy_enforces_fixed_origin_when_dynamic_hosts_are_disabled() {
        let matching_url = Url::parse("https://example.com/search?q=test").unwrap();
        assert_eq!(
            template_policy_decision(
                &Ok(Some(policy(false, false))),
                "https://example.com/search?q={{ request.query.q | urlencode }}",
                &matching_url
            ),
            Ok(())
        );

        let mismatched_url = Url::parse("https://evil.example/search?q=test").unwrap();
        assert_eq!(
            template_policy_decision(
                &Ok(Some(policy(false, false))),
                "https://example.com/search?q={{ request.query.q | urlencode }}",
                &mismatched_url
            ),
            Err("dynamic_host")
        );
    }

    #[test]
    fn template_policy_allows_other_origins_when_dynamic_hosts_are_enabled() {
        let final_url = Url::parse("https://evil.example/landing").unwrap();
        assert_eq!(
            template_policy_decision(
                &Ok(Some(policy(true, false))),
                "https://{{ request.query.host }}/landing",
                &final_url
            ),
            Ok(())
        );
    }
}
