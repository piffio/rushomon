/// KV sync helpers for custom domain dual-write
///
/// When a link is created, updated, or deleted, we must also update KV
/// for the custom domains on the same org, using the key format:
///   `{hostname}:{short_code}`
use crate::models::LinkMapping;
use crate::repositories::CustomDomainRepository;
use worker::Result;
use worker::d1::D1Database;
use worker::kv::KvStore;

/// Sync KV entries for an explicit hostname set for a specific `short_code`.
///
/// - `mapping = Some(m)` → write (or overwrite) the `{hostname}:{short_code}` key
/// - `mapping = None`    → delete the `{hostname}:{short_code}` key (link deleted/disabled)
pub async fn sync_custom_domain_kv_for_hostnames(
    kv: &KvStore,
    hostnames: &[String],
    short_code: &str,
    mapping: Option<&LinkMapping>,
) -> Result<()> {
    let mut first_error = None;
    for hostname in hostnames {
        let result = match mapping {
            Some(m) => {
                super::links::store_link_mapping_for_domain(kv, hostname, short_code, m).await
            }
            None => super::links::delete_link_mapping_for_domain(kv, hostname, short_code).await,
        };
        if let Err(error) = result
            && first_error.is_none()
        {
            first_error = Some(error);
        }
    }

    first_error.map_or_else(|| Ok(()), Err)
}

/// Sync KV entries for all active custom domains on an org for a specific `short_code`.
///
/// - `mapping = Some(m)` → write (or overwrite) the `{hostname}:{short_code}` key
/// - `mapping = None`    → delete the `{hostname}:{short_code}` key (link deleted/disabled)
pub async fn sync_custom_domain_kv(
    kv: &KvStore,
    db: &D1Database,
    org_id: &str,
    short_code: &str,
    mapping: Option<&LinkMapping>,
) -> Result<()> {
    let repo = CustomDomainRepository::new();
    let domains = if mapping.is_some() {
        repo.get_active_for_org(db, org_id).await?
    } else {
        repo.get_by_org(db, org_id).await?
    };
    let hostnames: Vec<String> = domains.into_iter().map(|domain| domain.hostname).collect();

    sync_custom_domain_kv_for_hostnames(kv, &hostnames, short_code, mapping).await
}

pub async fn delete_link_mapping_everywhere(
    db: &D1Database,
    kv: &KvStore,
    org_id: &str,
    short_code: &str,
) -> Result<()> {
    let bare_result = super::links::delete_link_mapping(kv, org_id, short_code).await;
    let domain_result = sync_custom_domain_kv(kv, db, org_id, short_code, None).await;
    bare_result?;
    domain_result
}

pub async fn delete_link_mapping_everywhere_for_hostnames(
    kv: &KvStore,
    org_id: &str,
    short_code: &str,
    hostnames: &[String],
) -> Result<()> {
    let bare_result = super::links::delete_link_mapping(kv, org_id, short_code).await;
    let domain_result = sync_custom_domain_kv_for_hostnames(kv, hostnames, short_code, None).await;
    bare_result?;
    domain_result
}
