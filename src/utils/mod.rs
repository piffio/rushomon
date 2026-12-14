pub mod cf_saas;
pub mod crypto;
pub mod device;
pub mod dns;
pub mod email;
pub mod env;
pub mod errors;
pub mod http;
pub mod mailto;
pub mod query_params;
pub mod short_code;
pub mod tags;
pub mod template;
pub mod template_policy;
pub mod time;
pub mod url;
pub mod url_normalization;
pub mod validation;

pub use crypto::{secure_compare, verify_polar_webhook_signature};
pub use env::{get_fallback_domain, get_frontend_url, is_mailgun_configured};
pub use errors::AppError;
pub use http::{get_client_ip, hash_ip};
pub use query_params::QueryParams;
pub use short_code::{generate_short_code, generate_short_code_with_length};
pub use tags::validate_and_normalize_tags;
pub use template::{
    TemplateContext, TemplateError, render_redirect_template, validate_redirect_template,
};
pub use template_policy::{
    extract_fixed_template_origin, fixed_template_origin_matches, validate_template_host_policy,
};
pub use time::now_timestamp;
pub use url_normalization::normalize_url_for_blacklist;
pub use validation::{
    normalize_tag, validate_destination, validate_destination_with_template_policy,
    validate_http_url, validate_short_code, validate_url,
};
