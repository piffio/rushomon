use crate::models::LinkMapping;
use worker::{Result, kv::KvStore};

const MIN_KV_TTL_SECONDS: u64 = 60;

/// KV key format: `link:{org_id}:{short_code`}
/// For Phase 1 (single domain), we use a simpler global format: `{short_code}`
fn make_key(_org_id: &str, short_code: &str) -> String {
    // Using global namespace for simplicity (Phase 1)
    // For multi-domain support, would use: format!("link:{}:{}", org_id, short_code)
    short_code.to_string()
}

/// KV key for custom-domain-scoped lookups: `{hostname}:{short_code}`
fn make_domain_key(hostname: &str, short_code: &str) -> String {
    format!("{hostname}:{short_code}")
}

/// Store a link mapping for a specific custom domain
pub async fn store_link_mapping_for_domain(
    kv: &KvStore,
    hostname: &str,
    short_code: &str,
    mapping: &LinkMapping,
) -> Result<()> {
    let key = make_domain_key(hostname, short_code);
    kv.put(&key, mapping)?.execute().await?;
    Ok(())
}

/// Get a link mapping for a specific custom domain
pub async fn get_link_mapping_for_domain(
    kv: &KvStore,
    hostname: &str,
    short_code: &str,
) -> Result<Option<LinkMapping>> {
    let key = make_domain_key(hostname, short_code);
    kv.get(&key)
        .json::<LinkMapping>()
        .await
        .map_err(|e| worker::Error::RustError(format!("KV error: {e:?}")))
}

/// Delete a link mapping for a specific custom domain
pub async fn delete_link_mapping_for_domain(
    kv: &KvStore,
    hostname: &str,
    short_code: &str,
) -> Result<()> {
    let key = make_domain_key(hostname, short_code);
    kv.delete(&key).await?;
    Ok(())
}

/// Store a link mapping in KV
pub async fn store_link_mapping(
    kv: &KvStore,
    org_id: &str,
    short_code: &str,
    mapping: &LinkMapping,
) -> Result<()> {
    let key = make_key(org_id, short_code);
    kv.put(&key, mapping)?.execute().await?;
    Ok(())
}

/// Get a link mapping from KV
pub async fn get_link_mapping(kv: &KvStore, short_code: &str) -> Result<Option<LinkMapping>> {
    // Note: For global namespace, we don't need org_id
    // For multi-tenant with org prefix, would need to iterate or use secondary lookup
    kv.get(short_code)
        .json::<LinkMapping>()
        .await
        .map_err(|e| worker::Error::RustError(format!("KV error: {e:?}")))
}

/// Delete a link mapping from KV
pub async fn delete_link_mapping(kv: &KvStore, org_id: &str, short_code: &str) -> Result<()> {
    let key = make_key(org_id, short_code);
    kv.delete(&key).await?;
    Ok(())
}

/// Check if a short code already exists (collision detection)
pub async fn short_code_exists(kv: &KvStore, short_code: &str) -> Result<bool> {
    Ok(kv.get(short_code).text().await?.is_some())
}

/// Update an existing link mapping in KV
pub async fn update_link_mapping(
    kv: &KvStore,
    short_code: &str,
    mapping: &LinkMapping,
) -> Result<()> {
    let value = serde_json::to_string(mapping)
        .map_err(|e| worker::Error::RustError(format!("Failed to serialize mapping: {e}")))?;

    // Use same TTL as original (optional expires_at)
    let mut put = kv.put(short_code, value)?;

    if let Some(expires_at) = mapping.expires_at {
        let now = chrono::Utc::now().timestamp();
        let ttl = (expires_at - now).max(0) as u64;
        // Cloudflare KV requires minimum 60 second TTL
        if ttl >= MIN_KV_TTL_SECONDS {
            put = put.expiration_ttl(ttl);
        }
        // If TTL < 60 seconds, don't set expiration_ttl
        // The link will remain active until explicitly deleted
    }

    put.execute().await?;
    Ok(())
}
