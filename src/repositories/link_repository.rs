//! Link repository — all SQL operations for the links domain.
//!
//! Covers:
//! - User-facing link CRUD (create, list, get, update, delete)
//! - Admin link listing and KV sync status
//! - Tag management per link (get, set, delete)
//! - Analytics event logging and click-count increment
//! - Export helpers
//! - Dashboard statistics

use crate::models::{
    AnalyticsEvent, Link,
    link::{LinkStatus, UtmParams},
};
use crate::repositories::OrgRepository;
use crate::utils::{normalize_url_for_blacklist, now_timestamp};
use serde::Serializer;
use std::fmt::Write as _;
use wasm_bindgen::JsValue;
use worker::d1::D1Database;
use worker::{Result, wasm_bindgen};

/// Serialize Option<i64> as Option<bool> for JSON responses (0 = false, 1 = true, NULL = None)
#[allow(clippy::ref_option)]
pub fn serialize_optional_int_as_bool<S>(
    value: &Option<i64>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    match value {
        Some(v) => serializer.serialize_some(&(*v != 0)),
        None => serializer.serialize_none(),
    }
}

/// Serialize a D1 INTEGER boolean as a JSON boolean.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub fn serialize_int_as_bool<S>(value: &i64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_bool(*value != 0)
}

// ─── Structs ──────────────────────────────────────────────────────────────────

/// Dashboard statistics for an organization
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct DashboardStats {
    pub total_links: i64,
    pub active_links: i64,
    pub total_clicks: i64,
}

/// Policy inputs needed for a template redirect, loaded in one D1 roundtrip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateRedirectPolicy {
    pub tier: String,
    pub dynamic_hosts_enabled: bool,
    pub blacklisted: bool,
}

/// Link with admin-only fields (creator email, org name)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AdminLinkBase {
    pub id: String,
    pub org_id: String,
    pub short_code: String,
    pub destination_url: String,
    #[serde(default, serialize_with = "serialize_int_as_bool")]
    pub is_template: i64,
    pub title: Option<String>,
    pub created_by: String,
    pub created_at: i64,
    pub updated_at: Option<i64>,
    pub expires_at: Option<i64>,
    pub status: String,
    pub click_count: i64,
    pub utm_params: Option<String>,
    #[serde(serialize_with = "serialize_optional_int_as_bool")]
    pub forward_query_params: Option<i64>, // Stored as INTEGER in D1 (0/1/NULL)
    pub redirect_type: String,
    pub ios_url: Option<String>,
    pub android_url: Option<String>,
    pub desktop_url: Option<String>,
    pub creator_email: String,
    pub org_name: String,
}

/// Admin link with KV sync status
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct AdminLink {
    #[serde(flatten)]
    pub base: AdminLinkBase,
    pub kv_sync_status: String, // "synced", "missing", "mismatched"
    pub kv_exists: bool,
}

// ─── Repository ───────────────────────────────────────────────────────────────

pub struct LinkRepository;

#[allow(dead_code)]
impl LinkRepository {
    pub const fn new() -> Self {
        Self
    }

    /// Load template redirect policy state for a link in one indexed query.
    ///
    /// The query combines the link's billing tier, the instance dynamic-host
    /// setting, and exact/domain blacklist predicates for the final mutated
    /// destination. Missing rows are treated as fail-closed by the caller.
    pub async fn get_template_redirect_policy(
        &self,
        db: &D1Database,
        link_id: &str,
        final_destination: &str,
    ) -> Result<Option<TemplateRedirectPolicy>> {
        let normalized_destination = normalize_url_for_blacklist(final_destination)
            .map_err(|e| worker::Error::RustError(format!("Failed to normalize URL: {e}")))?;
        let parsed = url::Url::parse(final_destination)
            .map_err(|e| worker::Error::RustError(format!("Failed to parse final URL: {e}")))?;
        let hostname = parsed
            .host_str()
            .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
            .filter(|host| !host.is_empty())
            .ok_or_else(|| worker::Error::RustError("No hostname in URL".to_string()))?;

        let stmt = db.prepare(
            "SELECT ba.tier AS tier,
                    COALESCE((SELECT value FROM settings WHERE key = 'template_dynamic_hosts_enabled' LIMIT 1), 'false') AS template_dynamic_hosts_enabled,
                    EXISTS(
                        SELECT 1 FROM destination_blacklist
                        WHERE (match_type = 'exact' AND destination = ?2)
                           OR (match_type = 'domain' AND (?3 = destination OR ?3 LIKE '%.' || destination))
                    ) AS blacklisted
             FROM links l
             JOIN organizations o ON o.id = l.org_id
             JOIN billing_accounts ba ON ba.id = o.billing_account_id
             WHERE l.id = ?1
             LIMIT 1",
        );
        let row: Option<serde_json::Value> = stmt
            .bind(&[
                link_id.into(),
                normalized_destination.into(),
                hostname.into(),
            ])?
            .first(None)
            .await?;

        let Some(row) = row else {
            return Ok(None);
        };
        let tier = row
            .get("tier")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        let dynamic_hosts_enabled = row
            .get("template_dynamic_hosts_enabled")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| value == "true");
        let blacklisted = row.get("blacklisted").is_some_and(|value| {
            value.as_bool().unwrap_or(false)
                || value.as_i64().is_some_and(|number| number != 0)
                || value.as_f64().is_some_and(|number| number != 0.0)
        });

        Ok(Some(TemplateRedirectPolicy {
            tier,
            dynamic_hosts_enabled,
            blacklisted,
        }))
    }

    // ─── User-facing CRUD ────────────────────────────────────────────────────

    /// Insert a new link into D1
    pub async fn create(&self, db: &D1Database, link: &Link) -> Result<()> {
        let utm_json = link.utm_params.as_ref().and_then(UtmParams::to_json_string);

        let stmt = db.prepare(
            "INSERT INTO links (id, org_id, short_code, destination_url, is_template, title, created_by, created_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)"
        );

        stmt.bind(&[
            link.id.clone().into(),
            link.org_id.clone().into(),
            link.short_code.clone().into(),
            link.destination_url.clone().into(),
            (if link.is_template { 1.0 } else { 0.0 }).into(),
            link.title
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            link.created_by.clone().into(),
            (link.created_at as f64).into(),
            link.expires_at.map_or(JsValue::NULL, |t| (t as f64).into()),
            link.status.as_str().into(),
            (link.click_count as f64).into(),
            utm_json.map_or(JsValue::NULL, std::convert::Into::into),
            link.forward_query_params
                .map_or(JsValue::NULL, |v| (i64::from(v) as f64).into()),
            link.redirect_type.clone().into(),
            link.ios_url
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            link.android_url
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            link.desktop_url
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            link.custom_domain
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
        ])?
        .run()
        .await?;

        Ok(())
    }

    /// Get a link by ID scoped to an org (active or disabled only)
    pub async fn get_by_id(
        &self,
        db: &D1Database,
        link_id: &str,
        org_id: &str,
    ) -> Result<Option<Link>> {
        let stmt = db.prepare(
            "SELECT id, org_id, short_code, destination_url, is_template, title, created_by, created_at, updated_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain
             FROM links
             WHERE id = ?1
             AND org_id = ?2
             AND status IN ('active', 'disabled')"
        );
        stmt.bind(&[link_id.into(), org_id.into()])?
            .first::<Link>(None)
            .await
    }

    /// Get a link by ID without org check — active only (public redirects)
    pub async fn get_by_id_no_auth(&self, db: &D1Database, link_id: &str) -> Result<Option<Link>> {
        let stmt = db.prepare(
            "SELECT id, org_id, short_code, destination_url, is_template, title, created_by, created_at, updated_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain
             FROM links
             WHERE id = ?1
             AND status = 'active'"
        );
        stmt.bind(&[link_id.into()])?.first::<Link>(None).await
    }

    /// Get a link by ID without org check — all statuses (admin operations)
    pub async fn get_by_id_no_auth_all(
        &self,
        db: &D1Database,
        link_id: &str,
    ) -> Result<Option<Link>> {
        let stmt = db.prepare(
            "SELECT id, org_id, short_code, destination_url, is_template, title, created_by, created_at, updated_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain
             FROM links
             WHERE id = ?1"
        );
        stmt.bind(&[link_id.into()])?.first::<Link>(None).await
    }

    /// Get a link by `short_code` scoped to an org (active or disabled)
    pub async fn get_by_short_code(
        &self,
        db: &D1Database,
        short_code: &str,
        org_id: &str,
    ) -> Result<Option<Link>> {
        let stmt = db.prepare(
            "SELECT id, org_id, short_code, destination_url, is_template, title, created_by, created_at, updated_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain
             FROM links
             WHERE short_code = ?1
             AND org_id = ?2
             AND status IN ('active', 'disabled')"
        );
        stmt.bind(&[short_code.into(), org_id.into()])?
            .first::<Link>(None)
            .await
    }

    /// Get an active link by `short_code` (public reporting)
    pub async fn get_active_by_short_code(
        &self,
        db: &D1Database,
        short_code: &str,
    ) -> Result<Option<Link>> {
        let stmt = db.prepare(
            "SELECT id, org_id, short_code, destination_url, is_template, title, created_by, created_at, updated_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain
             FROM links
             WHERE short_code = ?1
             AND status = 'active'"
        );
        stmt.bind(&[short_code.into()])?.first::<Link>(None).await
    }

    /// Get links for an org with search/filter/sort/tag-filter options
    #[allow(clippy::too_many_arguments)]
    pub async fn list_filtered(
        &self,
        db: &D1Database,
        org_id: &str,
        search: Option<&str>,
        status_filter: Option<&str>,
        sort: &str,
        limit: i64,
        offset: i64,
        tags_filter: Option<&[String]>,
    ) -> Result<Vec<Link>> {
        let mut query = String::from(
            "SELECT id, org_id, short_code, destination_url, is_template, title, created_by, created_at, updated_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain
             FROM links
             WHERE org_id = ?1"
        );

        let mut params: Vec<JsValue> = vec![org_id.into()];

        if let Some(status) = status_filter {
            let _ = write!(query, " AND status = ?{}", params.len() + 1);
            params.push(status.into());
        } else {
            query.push_str(" AND status IN ('active', 'disabled')");
        }

        if let Some(search_term) = search {
            let term = format!("%{}%", search_term.replace('%', "\\%").replace('_', "\\_"));
            let _ = write!(
                query,
                " AND (LOWER(title) LIKE LOWER(?{}) OR LOWER(short_code) LIKE LOWER(?{}) OR LOWER(destination_url) LIKE LOWER(?{}))",
                params.len() + 1,
                params.len() + 2,
                params.len() + 3
            );
            params.push(term.clone().into());
            params.push(term.clone().into());
            params.push(term.into());
        }

        if let Some(tags) = tags_filter {
            if tags.len() == 1 {
                let _ = write!(
                    query,
                    " AND EXISTS (SELECT 1 FROM link_tags lt WHERE lt.link_id = id AND lt.tag_name = ?{})",
                    params.len() + 1
                );
                params.push(tags[0].as_str().into());
            } else if !tags.is_empty() {
                let start_param = params.len() + 1;
                let placeholders: Vec<String> = (0..tags.len())
                    .map(|i| format!("?{}", start_param + i))
                    .collect();
                let _ = write!(
                    query,
                    " AND id IN (SELECT DISTINCT link_id FROM link_tags WHERE tag_name IN ({}))",
                    placeholders.join(", ")
                );
                for tag in tags {
                    params.push(tag.as_str().into());
                }
            }
        }

        let order_clause = match sort {
            "clicks" => " ORDER BY click_count DESC",
            "updated" => " ORDER BY updated_at DESC NULLS LAST",
            "title" => " ORDER BY title ASC NULLS LAST",
            "code" => " ORDER BY short_code ASC",
            _ => " ORDER BY created_at DESC",
        };
        query.push_str(order_clause);

        let _ = write!(
            query,
            " LIMIT ?{} OFFSET ?{}",
            params.len() + 1,
            params.len() + 2
        );
        params.push((limit as f64).into());
        params.push((offset as f64).into());

        let stmt = db.prepare(&query);
        let results = stmt.bind(&params)?.all().await?;
        results.results::<Link>()
    }

    /// Count links for an org with search/status/tag filters
    pub async fn count_filtered(
        &self,
        db: &D1Database,
        org_id: &str,
        search: Option<&str>,
        status_filter: Option<&str>,
        tags_filter: Option<&[String]>,
    ) -> Result<i64> {
        let mut query = String::from("SELECT COUNT(*) as count FROM links WHERE org_id = ?1");

        let mut params: Vec<JsValue> = vec![org_id.into()];

        if let Some(status) = status_filter {
            let _ = write!(query, " AND status = ?{}", params.len() + 1);
            params.push(status.into());
        } else {
            query.push_str(" AND status IN ('active', 'disabled')");
        }

        if let Some(search_term) = search {
            let term = format!("%{}%", search_term.replace('%', "\\%").replace('_', "\\_"));
            let _ = write!(
                query,
                " AND (LOWER(title) LIKE LOWER(?{}) OR LOWER(short_code) LIKE LOWER(?{}) OR LOWER(destination_url) LIKE LOWER(?{}))",
                params.len() + 1,
                params.len() + 2,
                params.len() + 3
            );
            params.push(term.clone().into());
            params.push(term.clone().into());
            params.push(term.into());
        }

        if let Some(tags) = tags_filter {
            if tags.len() == 1 {
                let _ = write!(
                    query,
                    " AND EXISTS (SELECT 1 FROM link_tags lt WHERE lt.link_id = id AND lt.tag_name = ?{})",
                    params.len() + 1
                );
                params.push(tags[0].as_str().into());
            } else if !tags.is_empty() {
                let start_param = params.len() + 1;
                let placeholders: Vec<String> = (0..tags.len())
                    .map(|i| format!("?{}", start_param + i))
                    .collect();
                let _ = write!(
                    query,
                    " AND id IN (SELECT DISTINCT link_id FROM link_tags WHERE tag_name IN ({}))",
                    placeholders.join(", ")
                );
                for tag in tags {
                    params.push(tag.as_str().into());
                }
            }
        }

        let stmt = db.prepare(&query);
        let result = stmt.bind(&params)?.first::<serde_json::Value>(None).await?;
        Ok(result.and_then(|v| v["count"].as_f64()).unwrap_or(0.0) as i64)
    }

    /// Update a link. Only provided fields are changed.
    /// For `expires_at`, `utm_params`, `forward_query_params`, device URLs:
    ///   None = don't update, Some(None) = clear to NULL, Some(Some(val)) = set to value
    #[allow(clippy::too_many_arguments, clippy::option_option)]
    pub async fn update(
        &self,
        db: &D1Database,
        link_id: &str,
        org_id: &str,
        destination_url: Option<&str>,
        is_template: Option<bool>,
        title: Option<&str>,
        status: Option<&str>,
        expires_at: Option<Option<i64>>,
        utm_params: Option<Option<&str>>,
        forward_query_params: Option<Option<bool>>,
        redirect_type: Option<&str>,
        ios_url: Option<Option<&str>>,
        android_url: Option<Option<&str>>,
        desktop_url: Option<Option<&str>>,
    ) -> Result<Link> {
        let now = now_timestamp();

        let mut query = String::from("UPDATE links SET updated_at = ?1");
        let mut params: Vec<JsValue> = vec![(now as f64).into()];
        let mut param_count = 2;

        if let Some(url) = destination_url {
            let _ = write!(query, ", destination_url = ?{param_count}");
            params.push(url.into());
            param_count += 1;
        }

        if let Some(value) = is_template {
            let _ = write!(query, ", is_template = ?{param_count}");
            params.push((if value { 1.0 } else { 0.0 }).into());
            param_count += 1;
        }

        if let Some(t) = title {
            let _ = write!(query, ", title = ?{param_count}");
            params.push(t.into());
            param_count += 1;
        }

        if let Some(s) = status {
            let _ = write!(query, ", status = ?{param_count}");
            params.push(s.into());
            param_count += 1;
        }

        if let Some(expires_val) = expires_at {
            let _ = write!(query, ", expires_at = ?{param_count}");
            params.push(expires_val.map_or(JsValue::NULL, |t| (t as f64).into()));
            param_count += 1;
        }

        if let Some(utm_val) = utm_params {
            let _ = write!(query, ", utm_params = ?{param_count}");
            params.push(utm_val.map_or(JsValue::NULL, std::convert::Into::into));
            param_count += 1;
        }

        if let Some(fwd_val) = forward_query_params {
            let _ = write!(query, ", forward_query_params = ?{param_count}");
            params.push(fwd_val.map_or(JsValue::NULL, |v| (i64::from(v) as f64).into()));
            param_count += 1;
        }

        if let Some(rt) = redirect_type {
            let _ = write!(query, ", redirect_type = ?{param_count}");
            params.push(rt.into());
            param_count += 1;
        }

        if let Some(ios_val) = ios_url {
            let _ = write!(query, ", ios_url = ?{param_count}");
            params.push(ios_val.map_or(JsValue::NULL, std::convert::Into::into));
            param_count += 1;
        }

        if let Some(android_val) = android_url {
            let _ = write!(query, ", android_url = ?{param_count}");
            params.push(android_val.map_or(JsValue::NULL, std::convert::Into::into));
            param_count += 1;
        }

        if let Some(desktop_val) = desktop_url {
            let _ = write!(query, ", desktop_url = ?{param_count}");
            params.push(desktop_val.map_or(JsValue::NULL, std::convert::Into::into));
            param_count += 1;
        }

        let _ = write!(
            query,
            " WHERE id = ?{} AND org_id = ?{}",
            param_count,
            param_count + 1
        );
        params.push(link_id.into());
        params.push(org_id.into());

        let stmt = db.prepare(&query);
        stmt.bind(&params)?.run().await?;

        self.get_by_id(db, link_id, org_id)
            .await?
            .ok_or_else(|| worker::Error::RustError("Link not found after update".to_string()))
    }

    /// Update link status by ID (admin operations — no org scope)
    pub async fn update_status_by_id(
        &self,
        db: &D1Database,
        link_id: &str,
        status: &str,
    ) -> Result<()> {
        let now = now_timestamp();
        let stmt = db.prepare("UPDATE links SET status = ?1, updated_at = ?2 WHERE id = ?3");
        stmt.bind(&[status.into(), (now as f64).into(), link_id.into()])?
            .run()
            .await?;
        Ok(())
    }

    /// Hard-delete a link and all its related data
    pub async fn hard_delete(&self, db: &D1Database, link_id: &str, org_id: &str) -> Result<()> {
        // Delete analytics events (FK constraint)
        let analytics_stmt = db.prepare("DELETE FROM analytics_events WHERE link_id = ?1");
        analytics_stmt.bind(&[link_id.into()])?.run().await?;

        // Delete link reports
        let reports_stmt = db.prepare("DELETE FROM link_reports WHERE link_id = ?1");
        reports_stmt.bind(&[link_id.into()])?.run().await?;

        // Delete link tag associations
        let tags_stmt = db.prepare("DELETE FROM link_tags WHERE link_id = ?1");
        tags_stmt.bind(&[link_id.into()])?.run().await?;

        // Delete the link itself
        let stmt = db.prepare("DELETE FROM links WHERE id = ?1 AND org_id = ?2");
        stmt.bind(&[link_id.into(), org_id.into()])?.run().await?;

        Ok(())
    }

    // ─── Analytics ────────────────────────────────────────────────────────────

    /// Increment the click counter for a link
    pub async fn increment_click_count(&self, db: &D1Database, link_id: &str) -> Result<()> {
        let stmt = db.prepare("UPDATE links SET click_count = click_count + 1 WHERE id = ?1");
        stmt.bind(&[link_id.into()])?.run().await?;
        Ok(())
    }

    /// Log an analytics event
    pub async fn log_analytics_event(&self, db: &D1Database, event: &AnalyticsEvent) -> Result<()> {
        let stmt = db.prepare(
            "INSERT INTO analytics_events (link_id, org_id, timestamp, referrer, user_agent, country, city)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
        );
        stmt.bind(&[
            event.link_id.clone().into(),
            event.org_id.clone().into(),
            (event.timestamp as f64).into(),
            event
                .referrer
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            event
                .user_agent
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            event
                .country
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            event
                .city
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
        ])?
        .run()
        .await?;
        Ok(())
    }

    /// Log an analytics event and atomically increment the per-link monthly click counter.
    /// D1's `batch` API executes the statements sequentially in a single implicit transaction,
    /// so if either insert fails the whole batch is rolled back.
    pub async fn log_analytics_event_and_increment(
        &self,
        db: &D1Database,
        event: &AnalyticsEvent,
        year_month: &str,
    ) -> Result<()> {
        let insert_event = db.prepare(
            "INSERT INTO analytics_events (link_id, org_id, timestamp, referrer, user_agent, country, city)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
        );
        let insert_counter = db.prepare(
            "INSERT INTO link_monthly_clicks (link_id, org_id, year_month, clicks, updated_at)
             VALUES (?1, ?2, ?3, 1, ?4)
             ON CONFLICT(link_id, year_month) DO UPDATE SET
               clicks = clicks + 1,
               updated_at = excluded.updated_at",
        );

        let insert_event = insert_event.bind(&[
            event.link_id.clone().into(),
            event.org_id.clone().into(),
            (event.timestamp as f64).into(),
            event
                .referrer
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            event
                .user_agent
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            event
                .country
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
            event
                .city
                .clone()
                .map_or(JsValue::NULL, std::convert::Into::into),
        ])?;

        let insert_counter = insert_counter.bind(&[
            event.link_id.clone().into(),
            event.org_id.clone().into(),
            year_month.into(),
            (event.timestamp as f64).into(),
        ])?;

        let _ = db.batch(vec![insert_event, insert_counter]).await?;
        Ok(())
    }

    // ─── Tags ─────────────────────────────────────────────────────────────────

    /// Get all tags for a single link, sorted alphabetically
    pub async fn get_tags(&self, db: &D1Database, link_id: &str) -> Result<Vec<String>> {
        let stmt =
            db.prepare("SELECT tag_name FROM link_tags WHERE link_id = ?1 ORDER BY tag_name ASC");
        let results = stmt.bind(&[link_id.into()])?.all().await?;
        let rows = results.results::<serde_json::Value>()?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                row["tag_name"]
                    .as_str()
                    .map(std::string::ToString::to_string)
            })
            .collect())
    }

    /// Get tags for multiple links in a single query. Returns `link_id` → tags map.
    pub async fn get_tags_for_links(
        &self,
        db: &D1Database,
        link_ids: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<String>>> {
        let mut map: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        if link_ids.is_empty() {
            return Ok(map);
        }

        let placeholders: Vec<String> = (1..=link_ids.len()).map(|i| format!("?{i}")).collect();
        let query = format!(
            "SELECT link_id, tag_name FROM link_tags WHERE link_id IN ({}) ORDER BY link_id, tag_name ASC",
            placeholders.join(", ")
        );

        let params: Vec<JsValue> = link_ids.iter().map(|id| id.as_str().into()).collect();
        let stmt = db.prepare(&query);
        let results = stmt.bind(&params)?.all().await?;
        let rows = results.results::<serde_json::Value>()?;

        for row in &rows {
            if let (Some(link_id), Some(tag_name)) =
                (row["link_id"].as_str(), row["tag_name"].as_str())
            {
                map.entry(link_id.to_string())
                    .or_default()
                    .push(tag_name.to_string());
            }
        }
        Ok(map)
    }

    /// Replace all tags for a link atomically (delete existing, insert new)
    pub async fn set_tags(
        &self,
        db: &D1Database,
        link_id: &str,
        org_id: &str,
        tags: &[String],
    ) -> Result<()> {
        let delete_stmt = db.prepare("DELETE FROM link_tags WHERE link_id = ?1");
        delete_stmt.bind(&[link_id.into()])?.run().await?;

        for tag in tags {
            // Ensure tag exists in tags table (for tag management features)
            let ensure_tag_stmt = db.prepare(
                "INSERT OR IGNORE INTO tags (org_id, tag_name, created_at) VALUES (?1, ?2, strftime('%s', 'now'))"
            );
            ensure_tag_stmt
                .bind(&[org_id.into(), tag.as_str().into()])?
                .run()
                .await?;

            // Create the link-tag association
            let insert_stmt =
                db.prepare("INSERT INTO link_tags (link_id, tag_name, org_id) VALUES (?1, ?2, ?3)");
            insert_stmt
                .bind(&[link_id.into(), tag.as_str().into(), org_id.into()])?
                .run()
                .await?;
        }
        Ok(())
    }

    /// Delete all tags for a link (called on link deletion)
    pub async fn delete_tags(&self, db: &D1Database, link_id: &str) -> Result<()> {
        let stmt = db.prepare("DELETE FROM link_tags WHERE link_id = ?1");
        stmt.bind(&[link_id.into()])?.run().await?;
        Ok(())
    }

    // ─── Dashboard ────────────────────────────────────────────────────────────

    /// Get dashboard statistics for an organization
    pub async fn get_dashboard_stats(
        &self,
        db: &D1Database,
        org_id: &str,
    ) -> Result<DashboardStats> {
        let stmt = db.prepare(
            "SELECT
                COUNT(*) as total_links,
                SUM(CASE WHEN status = 'active' THEN 1 ELSE 0 END) as active_links,
                SUM(click_count) as total_clicks
             FROM links
             WHERE org_id = ?1
             AND status IN ('active', 'disabled')",
        );

        let result = stmt
            .bind(&[org_id.into()])?
            .first::<serde_json::Value>(None)
            .await?;

        Ok(result.map_or(
            DashboardStats {
                total_links: 0,
                active_links: 0,
                total_clicks: 0,
            },
            |val| DashboardStats {
                total_links: val["total_links"].as_f64().unwrap_or(0.0) as i64,
                active_links: val["active_links"].as_f64().unwrap_or(0.0) as i64,
                total_clicks: val["total_clicks"].as_f64().unwrap_or(0.0) as i64,
            },
        ))
    }

    // ─── Export ───────────────────────────────────────────────────────────────

    /// Get all active/disabled links for an org (for CSV/JSON export)
    pub async fn get_all_for_export(&self, db: &D1Database, org_id: &str) -> Result<Vec<Link>> {
        let stmt = db.prepare(
            "SELECT id, org_id, short_code, destination_url, is_template, title, created_by, created_at, updated_at, expires_at, status, click_count, utm_params, forward_query_params, redirect_type, ios_url, android_url, desktop_url, custom_domain
             FROM links
             WHERE org_id = ?1
             AND status IN ('active', 'disabled')
             ORDER BY created_at DESC",
        );
        let results = stmt.bind(&[org_id.into()])?.all().await?;
        results.results::<Link>()
    }

    // ─── Admin ────────────────────────────────────────────────────────────────

    /// Get paginated admin link listing (base data, no KV status)
    pub async fn list_admin_base(
        &self,
        db: &D1Database,
        limit: i64,
        offset: i64,
        org_filter: Option<&str>,
        email_filter: Option<&str>,
        domain_filter: Option<&str>,
    ) -> Result<Vec<AdminLinkBase>> {
        let mut query = String::from(
            "SELECT l.id, l.org_id, l.short_code, l.destination_url, l.is_template, l.title, l.created_by, l.created_at, l.updated_at, l.expires_at, l.status, l.click_count, l.utm_params, l.forward_query_params, l.redirect_type, l.ios_url, l.android_url, l.desktop_url, u.email as creator_email, o.name as org_name
             FROM links l
             JOIN users u ON l.created_by = u.id
             JOIN organizations o ON l.org_id = o.id
             WHERE l.status IN ('active', 'disabled', 'blocked')"
        );

        let mut params: Vec<JsValue> = vec![];
        let mut param_count = 1;

        if let Some(org_id) = org_filter {
            let _ = write!(query, " AND l.org_id = ?{param_count}");
            params.push(org_id.into());
            param_count += 1;
        }

        if let Some(email) = email_filter {
            let _ = write!(query, " AND u.email LIKE ?{param_count}");
            params.push(format!("%{email}%").into());
            param_count += 1;
        }

        if let Some(domain) = domain_filter {
            let _ = write!(query, " AND l.destination_url LIKE ?{param_count}");
            params.push(format!("%{domain}%").into());
            param_count += 1;
        }

        let _ = write!(
            query,
            " ORDER BY l.created_at DESC LIMIT ?{} OFFSET ?{}",
            param_count,
            param_count + 1
        );
        params.push((limit as f64).into());
        params.push((offset as f64).into());

        let stmt = db.prepare(&query);
        let results = stmt.bind(&params)?.all().await?;
        results.results::<AdminLinkBase>()
    }

    /// Get paginated admin link listing with KV sync status
    #[allow(clippy::too_many_arguments)]
    pub async fn list_admin(
        &self,
        db: &D1Database,
        kv: &worker::kv::KvStore,
        limit: i64,
        offset: i64,
        org_filter: Option<&str>,
        email_filter: Option<&str>,
        domain_filter: Option<&str>,
    ) -> Result<Vec<AdminLink>> {
        let base_links = self
            .list_admin_base(db, limit, offset, org_filter, email_filter, domain_filter)
            .await?;

        let mut links_with_kv = Vec::new();
        for base_link in base_links {
            let (kv_sync_status, kv_exists) = self.check_kv_sync(kv, &base_link).await?;
            links_with_kv.push(AdminLink {
                base: base_link,
                kv_sync_status,
                kv_exists,
            });
        }
        Ok(links_with_kv)
    }

    /// Count admin links with filters
    pub async fn count_admin(
        &self,
        db: &D1Database,
        org_filter: Option<&str>,
        email_filter: Option<&str>,
        domain_filter: Option<&str>,
    ) -> Result<i64> {
        let mut query = String::from(
            "SELECT COUNT(*) as count FROM links l
             JOIN users u ON l.created_by = u.id
             WHERE l.status IN ('active', 'disabled', 'blocked')",
        );

        let mut params: Vec<JsValue> = vec![];
        let mut param_count = 1;

        if let Some(org_id) = org_filter {
            let _ = write!(query, " AND l.org_id = ?{param_count}");
            params.push(org_id.into());
            param_count += 1;
        }

        if let Some(email) = email_filter {
            let _ = write!(query, " AND u.email LIKE ?{param_count}");
            params.push(format!("%{email}%").into());
            param_count += 1;
        }

        if let Some(domain) = domain_filter {
            let _ = write!(query, " AND l.destination_url LIKE ?{param_count}");
            params.push(format!("%{domain}%").into());
        }

        let stmt = db.prepare(&query);
        let result = stmt.bind(&params)?.first::<serde_json::Value>(None).await?;
        Ok(result.and_then(|v| v["count"].as_f64()).unwrap_or(0.0) as i64)
    }

    /// Check KV sync status for a link
    pub async fn check_kv_sync(
        &self,
        kv: &worker::kv::KvStore,
        link: &AdminLinkBase,
    ) -> Result<(String, bool)> {
        use crate::kv;

        let kv_mapping = kv::get_link_mapping(kv, &link.short_code).await?;

        let should_exist = link.status == "active";

        if let Some(mapping) = kv_mapping {
            let is_active = mapping.status == LinkStatus::Active;

            if should_exist && is_active || !should_exist && !is_active {
                Ok(("synced".to_string(), true))
            } else {
                Ok(("mismatched".to_string(), true))
            }
        } else if should_exist {
            Ok(("missing".to_string(), false))
        } else {
            Ok(("synced".to_string(), false))
        }
    }

    /// Resolve all pending reports for a specific link
    pub async fn resolve_reports_for_link(
        &self,
        db: &D1Database,
        link_id: &str,
        status: &str,
        admin_notes: &str,
        admin_user_id: &str,
    ) -> Result<()> {
        let now = now_timestamp();
        let stmt = db.prepare(
            "UPDATE link_reports
             SET status = ?1, admin_notes = ?2, reviewed_by = ?3, reviewed_at = ?4
             WHERE link_id = ?5 AND status = 'pending'",
        );
        stmt.bind(&[
            status.into(),
            admin_notes.into(),
            admin_user_id.into(),
            (now as f64).into(),
            link_id.into(),
        ])?
        .run()
        .await?;
        Ok(())
    }

    // ─── KV sync helpers ──────────────────────────────────────────────────────

    /// Resolve whether `forward_query_params` should be applied for a link,
    /// falling back to the org-level setting if not set on the link itself.
    pub async fn resolved_forward_for_link(&self, db: &D1Database, link: &Link) -> bool {
        if let Some(value) = link.forward_query_params {
            value
        } else {
            let org_repo = OrgRepository::new();
            org_repo
                .get_forward_query_params(db, &link.org_id)
                .await
                .unwrap_or(false)
        }
    }

    /// Sync a link's KV mapping from its D1 state.
    /// Used after status changes (suspend, block) to keep KV consistent.
    pub async fn sync_kv_from_link(
        &self,
        db: &D1Database,
        kv_store: &worker::kv::KvStore,
        link: &Link,
    ) -> Result<()> {
        use crate::kv;
        match link.status {
            LinkStatus::Active => {
                let resolved_forward = self.resolved_forward_for_link(db, link).await;
                let mapping = link.to_mapping(resolved_forward);
                kv::update_link_mapping(kv_store, &link.short_code, &mapping).await?;
                kv::sync_custom_domain_kv(
                    kv_store,
                    db,
                    &link.org_id,
                    &link.short_code,
                    Some(&mapping),
                )
                .await
            }
            LinkStatus::Disabled | LinkStatus::Blocked => {
                kv::delete_link_mapping_everywhere(db, kv_store, &link.org_id, &link.short_code)
                    .await
            }
        }
    }

    pub async fn sync_domain_kv_from_link(
        &self,
        db: &D1Database,
        kv_store: &worker::kv::KvStore,
        link: &Link,
        hostname: &str,
    ) -> Result<()> {
        use crate::kv;
        match link.status {
            LinkStatus::Active => {
                let resolved_forward = self.resolved_forward_for_link(db, link).await;
                let mapping = link.to_mapping(resolved_forward);
                kv::links::store_link_mapping_for_domain(
                    kv_store,
                    hostname,
                    &link.short_code,
                    &mapping,
                )
                .await
            }
            LinkStatus::Disabled | LinkStatus::Blocked => {
                kv::links::delete_link_mapping_for_domain(kv_store, hostname, &link.short_code)
                    .await
            }
        }
    }
}

impl Default for LinkRepository {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod admin_link_serialization_tests {
    use super::*;

    #[test]
    fn test_admin_link_base_deserializes_i64_as_bool() {
        // Test that AdminLinkBase can deserialize forward_query_params as i64
        let json = r#"{
            "id": "test-id",
            "org_id": "org-1",
            "short_code": "abc123",
            "destination_url": "https://example.com",
            "title": null,
            "created_by": "user-1",
            "created_at": 1234567890,
            "updated_at": null,
            "expires_at": null,
            "status": "active",
            "click_count": 0,
            "utm_params": null,
            "forward_query_params": 1,
            "redirect_type": "301",
            "creator_email": "test@example.com",
            "org_name": "Test Org"
        }"#;

        let admin_link: AdminLinkBase = serde_json::from_str(json).unwrap();
        assert_eq!(admin_link.forward_query_params, Some(1));
    }

    #[test]
    fn test_admin_link_base_serializes_i64_as_bool() {
        // Test that AdminLinkBase serializes forward_query_params as bool
        let admin_link = AdminLinkBase {
            id: "test-id".to_string(),
            org_id: "org-1".to_string(),
            short_code: "abc123".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: 0,
            title: None,
            created_by: "user-1".to_string(),
            created_at: 1234567890,
            updated_at: None,
            expires_at: None,
            status: "active".to_string(),
            click_count: 0,
            utm_params: None,
            forward_query_params: Some(1),
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            creator_email: "test@example.com".to_string(),
            org_name: "Test Org".to_string(),
        };

        let json = serde_json::to_string(&admin_link).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        // The serializer should convert i64 to bool
        assert_eq!(parsed["forward_query_params"], true);
    }

    #[test]
    fn test_admin_link_base_serializes_zero_as_false() {
        // Test that forward_query_params = 0 serializes to false
        let admin_link = AdminLinkBase {
            id: "test-id".to_string(),
            org_id: "org-1".to_string(),
            short_code: "abc123".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: 0,
            title: None,
            created_by: "user-1".to_string(),
            created_at: 1234567890,
            updated_at: None,
            expires_at: None,
            status: "active".to_string(),
            click_count: 0,
            utm_params: None,
            forward_query_params: Some(0),
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            creator_email: "test@example.com".to_string(),
            org_name: "Test Org".to_string(),
        };

        let json = serde_json::to_string(&admin_link).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["forward_query_params"], false);
    }

    #[test]
    fn test_admin_link_base_serializes_null_as_none() {
        // Test that forward_query_params = NULL serializes to null
        let admin_link = AdminLinkBase {
            id: "test-id".to_string(),
            org_id: "org-1".to_string(),
            short_code: "abc123".to_string(),
            destination_url: "https://example.com".to_string(),
            is_template: 0,
            title: None,
            created_by: "user-1".to_string(),
            created_at: 1234567890,
            updated_at: None,
            expires_at: None,
            status: "active".to_string(),
            click_count: 0,
            utm_params: None,
            forward_query_params: None,
            redirect_type: "301".to_string(),
            ios_url: None,
            android_url: None,
            desktop_url: None,
            creator_email: "test@example.com".to_string(),
            org_name: "Test Org".to_string(),
        };

        let json = serde_json::to_string(&admin_link).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(parsed["forward_query_params"].is_null());
    }
}
