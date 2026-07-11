// Repositories layer - Data access and persistence
//
// Repositories handle database queries, KV operations, and data serialization.
// They return domain models and hide persistence details from services.
//
// Dependencies allowed:
// - models/
// - db/ (legacy, will be phased out)
// - kv/
//
// Dependencies NOT allowed:
// - api/ (would create circular dependency)
// - services/ (would create circular dependency)
// - Business logic (belongs in services)

// Add repository modules here as they are created:
pub mod analytics_repository;
pub mod api_key_repository;
pub mod billing_repository;
pub mod blacklist_repository;
pub mod custom_domain_repository;
pub mod link_repository;
pub mod notification_preferences_repository;
pub mod org_domain_repository;
pub mod org_repository;
pub mod pending_actions_repository;
pub mod product_repository;
pub mod report_repository;
pub mod settings_repository;
pub mod tag_repository;
pub mod user_repository;
pub use analytics_repository::AnalyticsRepository;
pub use api_key_repository::ApiKeyRepository;
pub use billing_repository::BillingRepository;
pub use blacklist_repository::BlacklistRepository;
pub use custom_domain_repository::CustomDomainRepository;
pub use link_repository::{LinkRepository, TemplateRedirectPolicy};
pub use org_domain_repository::OrgDomainRepository;
pub use org_repository::OrgRepository;
pub use pending_actions_repository::PendingActionsRepository;
pub use product_repository::ProductRepository;
pub use report_repository::ReportRepository;
pub use settings_repository::SettingsRepository;
pub use tag_repository::TagRepository;
pub use user_repository::UserRepository;
