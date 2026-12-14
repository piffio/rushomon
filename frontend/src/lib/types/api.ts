export interface User {
  id: string;
  email: string;
  name: string | null;
  avatar_url: string | null;
  oauth_provider: string;
  oauth_id: string;
  org_id: string;
  role: "admin" | "member";
  created_at: number;
  suspended_at: number | null;
  suspension_reason: string | null;
  suspended_by: string | null;
  last_login_at: number | null;
  billing_account_id?: string | null;
  billing_account_tier?: string | null;
}

export type LinkStatus = "active" | "disabled" | "blocked";

export interface UtmParams {
  utm_source?: string;
  utm_medium?: string;
  utm_campaign?: string;
  utm_term?: string;
  utm_content?: string;
  utm_ref?: string;
}

export interface Link {
  id: string;
  org_id: string;
  short_code: string;
  destination_url: string;
  is_template: boolean;
  title: string | null;
  created_by: string;
  created_at: number;
  updated_at: number | null;
  expires_at: number | null;
  status: LinkStatus;
  click_count: number;
  tags: string[];
  utm_params?: UtmParams | null;
  forward_query_params?: boolean | null;
  redirect_type: string; // "301" or "307"
  ios_url?: string | null;
  android_url?: string | null;
  desktop_url?: string | null;
  custom_domain?: string | null;
}

export interface TagWithCount {
  name: string;
  count: number;
  created_at: number;
  last_used_at: number | null;
  color_index: number | null;
}

// Tag merge request
export interface MergeTagsRequest {
  source_tags: string[];
  destination_tag: string;
}

// Tag merge result
export interface MergeTagsResult {
  affected_links: number;
  merged_tags: string[];
  destination_tag: string;
}

// Similar tag group for analytics
export interface SimilarTagGroup {
  tags: string[];
  suggestion: string;
}

// Comprehensive tag analytics
export interface TagAnalytics {
  total_tags: number;
  used_tags: number;
  unused_tags: number;
  top_tags: TagWithCount[];
  unused_tag_names: string[];
  similar_tag_groups: SimilarTagGroup[];
}

export interface CreateLinkRequest {
  destination_url: string;
  is_template?: boolean;
  short_code?: string;
  title?: string;
  expires_at?: number;
  tags?: string[];
  utm_params?: UtmParams;
  forward_query_params?: boolean;
  redirect_type: string; // "301" or "307" - required field with default "301"
  ios_url?: string;
  android_url?: string;
  desktop_url?: string;
  custom_domain?: string;
}

export interface UpdateLinkRequest {
  destination_url?: string;
  is_template?: boolean;
  title?: string;
  expires_at?: number; // Unix timestamp in seconds to set expiration
  clear_expiration?: boolean; // Set to true to clear expiration
  status?: LinkStatus;
  tags?: string[];
  utm_params?: UtmParams;
  forward_query_params?: boolean;
  redirect_type?: string; // "301" or "307"
  ios_url?: string;
  android_url?: string;
  desktop_url?: string;
  clear_ios_url?: boolean;
  clear_android_url?: boolean;
  clear_desktop_url?: boolean;
}

export interface OrgSettings {
  forward_query_params: boolean;
  exclude_ambiguous_chars: boolean;
}

export interface ApiError {
  message: string;
  status: number;
  data?: unknown; // Full error response data for detailed error handling
}

export interface PaginationMeta {
  page: number;
  limit: number;
  total: number;
  total_pages: number;
  has_next: boolean;
  has_prev: boolean;
}

export interface DashboardStats {
  total_links: number;
  active_links: number;
  total_clicks: number;
}

export interface PaginatedResponse<T> {
  data: T[];
  pagination: PaginationMeta;
  stats?: DashboardStats;
}

export interface ClicksOverTime {
  date: string;
  count: number;
}

export interface ReferrerCount {
  referrer: string;
  count: number;
}

export interface CountryCount {
  country: string;
  count: number;
}

export interface UserAgentCount {
  user_agent: string;
  count: number;
}

export interface LinkAnalyticsResponse {
  link: Link;
  total_clicks_in_range: number;
  clicks_over_time: ClicksOverTime[];
  top_referrers: ReferrerCount[];
  top_countries: CountryCount[];
  top_user_agents: UserAgentCount[];
  analytics_gated?: boolean;
  gated_reason?: string;
}

export interface TopLinkCount {
  link_id: string;
  short_code: string;
  title: string | null;
  count: number;
  custom_domain?: string | null;
}

export interface OrgAnalyticsResponse {
  total_clicks: number;
  unique_links_clicked: number;
  clicks_over_time: ClicksOverTime[];
  top_links: TopLinkCount[];
  top_referrers: ReferrerCount[];
  top_countries: CountryCount[];
  top_user_agents: UserAgentCount[];
  analytics_gated?: boolean;
  gated_reason?: string;
}

export interface UsageResponse {
  tier: string;
  limits: {
    max_links_per_month: number | null;
    analytics_retention_days: number | null;
    allow_custom_short_code: boolean;
    allow_utm_parameters: boolean;
    allow_query_forwarding: boolean;
    allow_device_routing: boolean;
    max_tags: number | null;
    max_custom_domains: number | null;
  };
  usage: {
    links_created_this_month: number;
    tags_count: number;
  };
  next_reset?: {
    utc: string;
    timestamp: number;
  };
}

// Admin moderation types
export interface AdminLink {
  id: string;
  org_id: string;
  short_code: string;
  destination_url: string;
  is_template: boolean;
  title: string | null;
  created_by: string;
  created_at: number;
  updated_at: number | null;
  expires_at: number | null;
  status: LinkStatus;
  click_count: number;
  creator_email: string;
  org_name: string;
  kv_sync_status: "synced" | "missing" | "mismatched";
  kv_exists: boolean;
}

export interface BlacklistEntry {
  id: string;
  destination: string;
  match_type: "exact" | "domain";
  reason: string;
  created_by: string;
  created_at: number;
}

export interface BlockDestinationRequest {
  destination: string;
  match_type?: "exact" | "domain";
  reason: string;
}

export interface BlockDestinationResponse {
  success: boolean;
  message: string;
  blocked_links: number;
  already_blocked?: boolean;
}

export interface SuspendUserRequest {
  reason: string;
}

export interface UpdateLinkStatusRequest {
  status: LinkStatus;
}

export interface LinkReport {
  id: string;
  link_id: string;
  reason: string;
  reporter_user_id?: string;
  reporter_email?: string;
  status: "pending" | "reviewed" | "dismissed";
  admin_notes?: string;
  reviewed_by?: string;
  reviewed_at?: number;
  created_at: number;
}

export interface LinkReportWithLink {
  id: string;
  link_id: string;
  link: AdminLink;
  reason: string;
  reporter_user_id?: string;
  reporter_email?: string;
  status: "pending" | "reviewed" | "dismissed";
  admin_notes?: string;
  reviewed_by?: string;
  reviewed_at?: number;
  created_at: number;
  report_count: number; // For grouping
}

export interface AdminReportsResponse {
  reports: LinkReportWithLink[];
  pagination: {
    page: number;
    limit: number;
    total: number;
    pages: number;
  };
}

export interface UpdateReportStatusRequest {
  status: "reviewed" | "dismissed";
  admin_notes?: string;
}

export interface AdminLinksResponse {
  links: AdminLink[];
  total: number;
  page: number;
  limit: number;
}

// ─── Notification Preference Types ───────────────────────────────────────────

export interface NotificationPreferences {
  /** Receive a monthly stats summary email at the start of each month. Defaults to true. */
  email_monthly_stats: boolean;
}

// ─── Org Management Types ─────────────────────────────────────────────────────

export interface OrgWithRole {
  id: string;
  name: string;
  tier: string;
  role: "owner" | "admin" | "member";
  joined_at: number;
  billing_account_id: string | null;
}

export interface OrgMember {
  user_id: string;
  email: string;
  name: string | null;
  avatar_url: string | null;
  role: "owner" | "admin" | "member";
  joined_at: number;
}

export interface OrgInvitation {
  id: string;
  org_id: string;
  invited_by: string;
  email: string;
  role: string;
  created_at: number;
  expires_at: number;
  accepted_at: number | null;
}

export interface OrgDetails {
  org: {
    id: string;
    name: string;
    tier: string;
    created_at: number;
    role: "owner" | "admin" | "member";
    logo_url: string | null;
    link_count: number;
    billing_account_id: string | null;
  };
  members: OrgMember[];
  pending_invitations: OrgInvitation[];
}

export interface InviteInfo {
  valid: boolean;
  reason?: string;
  org_name?: string;
  invited_by?: string;
  email?: string;
  expires_at?: number;
  is_member?: boolean;
}

export interface OrgMemberExclusion {
  id: string;
  org_id: string;
  user_id: string;
  email: string;
  created_by: string;
  created_at: number;
}

export interface OrgDomain {
  id: string;
  org_id: string;
  domain: string;
  verification_method: string;
  verification_token?: string;
  is_verified: boolean;
  created_at: number;
  verified_at?: number;
  /** Server-computed hint: does this domain use Cloudflare nameservers? */
  is_cloudflare?: boolean;
}

export interface ListOrgsResponse {
  orgs: OrgWithRole[];
  current_org_id: string;
}

// ─── Billing Account Types ────────────────────────────────────────────────────

export interface BillingAccountWithStats {
  id: string;
  owner_user_id: string;
  owner_email: string;
  owner_name: string | null;
  tier: string;
  org_count: number;
  total_members: number;
  links_created_this_month: number;
  created_at: number;
}

export interface OrgWithMembersCount {
  id: string;
  name: string;
  slug: string;
  member_count: number;
  link_count: number;
  created_at: number;
}

export interface UsageStats {
  links_created_this_month: number;
  max_links_per_month: number | null;
  year_month: string;
}

export interface BillingAccountMember {
  id: string;
  name: string | null;
  email: string;
}

export interface BillingAccountDetails {
  account: {
    id: string;
    owner_user_id: string;
    tier: string;
    created_at: number;
  };
  owner: User;
  organizations: OrgWithMembersCount[];
  usage: UsageStats;
  subscription?: {
    id: string;
    status: string;
    plan: string;
    interval: string;
    amount_cents?: number;
    currency?: string;
    discount_name?: string;
    current_period_end?: number;
    current_period_start?: number;
    cancel_at_period_end?: boolean;
    canceled_at?: number;
    pending_cancellation?: number;
  };
}

export interface ListBillingAccountsResponse {
  accounts: BillingAccountWithStats[];
  total: number;
  page: number;
  limit: number;
  next_reset?: {
    utc: string;
    timestamp: number;
  };
}

// ─── Ownership Transfer Types ─────────────────────────────────────────────────

export interface InitiateTransferResponse {
  success: boolean;
  message: string;
  token: string;
  expires_at: number;
  to_email: string;
}

export interface TransferInfo {
  token: string;
  billing_account_id: string;
  billing_account_tier: string;
  from_user_name: string | null;
  from_user_email: string;
  to_email: string;
  expires_at: number;
}
