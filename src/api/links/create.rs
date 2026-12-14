use crate::auth;
use crate::kv;
use crate::middleware::{RateLimitConfig, RateLimiter, is_kv_rate_limiting_enabled};
use crate::models::link::{CreateLinkRequest, Link, LinkStatus};
use crate::repositories::{CustomDomainRepository, OrgRepository};
use crate::services::{LinkService, SettingsService};
use crate::utils::validate_and_normalize_tags;
use crate::utils::{now_timestamp, validate_destination_with_template_policy, validate_short_code};
use worker::d1::D1Database;
use worker::{Request, Response, Result, RouteContext, console_log};

#[utoipa::path(
    post,
    path = "/api/links",
    tag = "Links",
    summary = "Create a link",
    description = "Creates a normal or inline MiniJinja template link for the authenticated organization. Template links require Pro+, a 307 redirect, the restricted template subset, and the instance template host policy. Respects monthly tier limits and optionally accepts a custom short code, UTM parameters, tags, expiry, and device destinations",
    request_body(content = CreateLinkRequest, description = "Link creation payload"),
    responses(
        (status = 201, description = "Link created", body = Link),
        (status = 400, description = "Invalid request body or URL"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Monthly link limit reached for current tier"),
        (status = 409, description = "Short code already in use"),
    ),
    security(
        ("Bearer" = []),
        ("session_cookie" = [])
    )
)]
pub async fn handle_create_link(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let user_ctx = match auth::authenticate_request(&req, &ctx).await {
        Ok(ctx) => ctx,
        Err(e) => return Ok(e.into_response()),
    };
    let user_id = &user_ctx.user_id;
    let org_id = &user_ctx.org_id;

    let kv = ctx.kv("URL_MAPPINGS")?;
    let rate_limit_key = RateLimiter::user_key("create_link", user_id);
    let rate_limit_config = RateLimitConfig::link_creation();

    if let Err(err) = RateLimiter::check(
        &kv,
        &rate_limit_key,
        &rate_limit_config,
        is_kv_rate_limiting_enabled(&ctx.env),
    )
    .await
    {
        console_log!(
            "{}",
            serde_json::json!({
                "event": "rate_limit_hit",
                "endpoint": "create_link",
                "limit_type": "user",
                "user_id": user_id,
                "level": "warn"
            })
        );
        let mut response = Response::error(err.to_error_response(), 429)?;
        if let Some(retry_after) = err.retry_after() {
            response
                .headers_mut()
                .set("Retry-After", &retry_after.to_string())?;
        }
        response.headers_mut().set(
            "X-RateLimit-Limit",
            &rate_limit_config.max_requests.to_string(),
        )?;
        return Ok(response);
    }

    let db = ctx.env.get_binding::<D1Database>("rushomon")?;

    let link_service = LinkService::new();
    let quota_ctx = match link_service.check_quota(&db, org_id).await {
        Ok(q) => q,
        Err(e) => return Ok(e.into_response()),
    };
    let limits = quota_ctx.tier_limits();

    let raw_body: serde_json::Value = match req.json().await {
        Ok(body) => body,
        Err(e) => {
            return Response::error(format!("Invalid JSON: {e}"), 400);
        }
    };

    let expected_fields = [
        "destination_url",
        "is_template",
        "short_code",
        "title",
        "expires_at",
        "tags",
        "utm_params",
        "forward_query_params",
        "redirect_type",
        "ios_url",
        "android_url",
        "desktop_url",
        "custom_domain",
    ];
    if let Some(obj) = raw_body.as_object() {
        for field_name in obj.keys() {
            if !expected_fields.contains(&field_name.as_str()) {
                return Response::error(
                    format!(
                        "Unknown field '{field_name}'. Expected fields: destination_url, is_template (optional), short_code (optional), title (optional), expires_at (optional), tags (optional), utm_params (optional, Pro+), forward_query_params (optional, Pro+), redirect_type (optional, defaults to 301), ios_url (optional, Business+), android_url (optional, Business+), desktop_url (optional, Business+), custom_domain (optional)"
                    ),
                    400,
                );
            }
        }
    } else {
        return Response::error("Request body must be a JSON object", 400);
    }

    let body: CreateLinkRequest = match serde_json::from_value(raw_body) {
        Ok(body) => body,
        Err(e) => {
            return Response::error(format!("Invalid request format: {e}"), 400);
        }
    };

    let is_pro_or_above = quota_ctx.is_pro_or_above();
    if body.is_template && !is_pro_or_above {
        return Response::error("Template links require a Pro plan or above.", 403);
    }

    let dynamic_hosts_enabled = if body.is_template {
        match SettingsService::new()
            .template_dynamic_hosts_enabled(&db)
            .await
        {
            Ok(enabled) => enabled,
            Err(e) => return Err(e),
        }
    } else {
        false
    };

    let destination_url = match validate_destination_with_template_policy(
        &body.destination_url,
        body.is_template,
        dynamic_hosts_enabled,
    ) {
        Ok(url) => url,
        Err(e) => {
            return Response::error(format!("Invalid destination URL: {e}"), 400);
        }
    };

    if !body.is_template
        && let Err(e) = link_service.check_blacklist(&db, &destination_url).await
    {
        return Ok(e.into_response());
    }

    if body.is_template && body.redirect_type != "307" {
        return Response::error("Template links require a 307 temporary redirect", 400);
    }

    let validate_device_url = |destination: &Option<String>| -> Result<Option<String>, String> {
        destination
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| {
                validate_destination_with_template_policy(
                    value,
                    body.is_template,
                    dynamic_hosts_enabled,
                )
            })
            .transpose()
    };
    let ios_url = match validate_device_url(&body.ios_url) {
        Ok(value) => value,
        Err(error) => return Response::error(format!("Invalid iOS URL: {error}"), 400),
    };
    let android_url = match validate_device_url(&body.android_url) {
        Ok(value) => value,
        Err(error) => return Response::error(format!("Invalid Android URL: {error}"), 400),
    };
    let desktop_url = match validate_device_url(&body.desktop_url) {
        Ok(value) => value,
        Err(error) => return Response::error(format!("Invalid desktop URL: {error}"), 400),
    };

    if let Some(ref title) = body.title
        && title.len() > 200
    {
        return Response::error("Title must be 200 characters or less", 400);
    }

    let allow_custom = limits.as_ref().is_some_and(|l| l.allow_custom_short_code);
    if body.short_code.is_some() && !allow_custom {
        return Response::error(
            "Custom short codes are not available on the free tier. Upgrade to Pro.",
            403,
        );
    }

    let wants_pro_features = body.utm_params.as_ref().is_some_and(|u| !u.is_empty())
        || body.forward_query_params.is_some()
        || body.redirect_type != "301"
        || body.is_template;
    if wants_pro_features && !is_pro_or_above {
        let error_msg = if body.is_template {
            "Template links require a Pro plan or above."
        } else if body.redirect_type != "301" {
            "Custom redirect types (307) require a Pro plan or above."
        } else {
            "UTM parameters and query parameter forwarding require a Pro plan or above."
        };
        return Response::error(error_msg, 403);
    }

    // Check device routing tier requirement
    let wants_device_routing =
        body.ios_url.is_some() || body.android_url.is_some() || body.desktop_url.is_some();
    let allow_device_routing = limits.as_ref().is_some_and(|l| l.allow_device_routing);
    if wants_device_routing && !allow_device_routing {
        return Response::error(
            "Device-based routing is available on Business tier and above.",
            403,
        );
    }

    // Validate custom_domain if provided: it must be an active domain on this org.
    let custom_domain: Option<String> = if let Some(ref hostname) = body.custom_domain {
        let repo = CustomDomainRepository::new();
        // First check if domain exists at all (including inactive)
        let domain = repo
            .get_by_hostname_and_org(&db, hostname, org_id)
            .await
            .map_err(|e| {
                worker::Error::RustError(format!("Failed to query custom domains: {e:?}"))
            })?;

        match domain {
            Some(d) => {
                if d.status == crate::models::custom_domain::STATUS_INACTIVE_DOWNGRADE {
                    return Response::error(
                        "This custom domain has been deactivated due to a plan downgrade. Upgrade your plan to reactivate it and create new links.",
                        403,
                    );
                }
                if d.status != crate::models::custom_domain::STATUS_ACTIVE {
                    return Response::error(
                        "The specified custom domain is not active. Please verify your domain first.",
                        400,
                    );
                }
                Some(hostname.clone())
            }
            None => {
                return Response::error(
                    "The specified custom domain is not registered for your organization.",
                    400,
                );
            }
        }
    } else {
        None
    };

    let kv = ctx.kv("URL_MAPPINGS")?;

    let lengths = SettingsService::new().get_code_length_settings(&db).await?;

    let short_code = if let Some(custom_code) = body.short_code {
        match validate_short_code(&custom_code) {
            Ok(code) => code,
            Err(e) => {
                return Response::error(format!("Invalid short code: {e}"), 400);
            }
        }

        if custom_code.len() < lengths.effective_custom_min {
            return Response::error(
                format!(
                    "Custom short code must be at least {} characters",
                    lengths.effective_custom_min
                ),
                400,
            );
        }

        if kv::links::short_code_exists(&kv, &custom_code).await? {
            return Response::error("Short code already in use", 409);
        }

        custom_code
    } else {
        let exclude_ambiguous = OrgRepository::new()
            .get_exclude_ambiguous_chars(&db, org_id)
            .await?;
        link_service
            .generate_progressive_short_code(
                &kv,
                &db,
                &ctx.env,
                lengths.min_random_length,
                lengths.system_min_length,
                exclude_ambiguous,
            )
            .await?
    };

    let normalized_tags = if let Some(tags) = body.tags {
        match validate_and_normalize_tags(&tags) {
            Ok(t) => t,
            Err(e) => return Response::error(e.to_string(), 400),
        }
    } else {
        Vec::new()
    };

    // Only check tag limits if we're actually adding tags
    if !normalized_tags.is_empty()
        && let Some(ref tier_limits) = limits
        && let Some(max_tags) = tier_limits.max_tags
        && let Err(e) = link_service
            .check_tag_limit(
                &db,
                &quota_ctx.billing_account_id,
                &normalized_tags,
                max_tags,
            )
            .await
    {
        return Ok(e.into_response());
    }

    let link_id = uuid::Uuid::new_v4().to_string();
    let now = now_timestamp();
    let utm_params = body.utm_params.filter(|u| !u.is_empty());

    let link = Link {
        id: link_id.clone(),
        org_id: org_id.clone(),
        short_code: short_code.clone(),
        destination_url: destination_url.clone(),
        is_template: body.is_template,
        title: body.title,
        created_by: user_id.clone(),
        created_at: now,
        updated_at: None,
        expires_at: body.expires_at,
        status: LinkStatus::Active,
        click_count: 0,
        tags: normalized_tags.clone(),
        utm_params,
        forward_query_params: body.forward_query_params,
        redirect_type: body.redirect_type.clone(),
        ios_url,
        android_url,
        desktop_url,
        custom_domain,
    };

    let link_service = LinkService::new();
    link_service
        .create_link(&db, &kv, &link, &normalized_tags, org_id)
        .await
        .map_err(|e| worker::Error::RustError(e.to_string()))?;

    Response::from_json(&link)
}
