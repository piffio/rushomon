pub mod links;
pub mod sync;

pub use links::{get_link_mapping, update_link_mapping};
pub use sync::{
    delete_link_mapping_everywhere, delete_link_mapping_everywhere_for_hostnames,
    sync_custom_domain_kv, sync_custom_domain_kv_for_hostnames,
};
