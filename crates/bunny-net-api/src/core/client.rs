use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Context, Result};
use reqwest::{
    StatusCode,
    header::{self},
};

// `format_debug_body` used to live here; it moved to `crate::recording::debug`
// (iter-81) so every domain client can share it. Re-exported at this path for
// backward compatibility.
use crate::dry_run::check_dry_run;
pub use crate::recording::debug::format_debug_body;
use crate::recording::debug::print_debug_request_body;
use crate::recording::{capture_request, maybe_record_response};

use super::scoped_keys::{
    CopyScopedApiKey, CreateScopedApiKey, CreatedScopedApiKey, ScopedApiKey, ScopedResourceType,
};
use super::types::{
    AccountStatistics, AddDnsRecord, ApiError, ApiKey, BillingDetails, BillingSummaryEntry,
    Country, CreateDnsZone, CreatePullZone, CreateStorageZone, CreateVideoLibrary, DnsImportResult,
    DnsRecord, DnsRecordScanResult, DnsRecordScanTrigger, DnsSecDsRecord, DnsZone,
    DnsZoneStatistics, ExternalDnsCertificateRecord, OptimizerStatistics,
    OriginShieldQueueStatistics, PaginatedList, PaymentRequest, PullZone, PullZoneCount,
    PullZonePrivateKeyType, PurgeCache, Region, SafeHopStatistics, SearchResults, StatisticsQuery,
    StorageRegion, StorageZone, StorageZoneEgressStatistics, StorageZoneStatistics,
    TriggerDnsRecordScan, UpdateDnsRecord, UpdateDnsZone, UpdatePullZone, UpdateStorageZone,
    UpdateVideoLibrary, UserAuditLogList, UserAuditQuery, VideoLanguage, VideoLibrary,
    VideoLibraryDrmStatistics, VideoLibraryTranscribingStatistics, ZoneAvailability,
};

const DEFAULT_BASE_URL: &str = "https://api.bunny.net";
/// Maximum items per page accepted by the bunny.net API.
const DEFAULT_PER_PAGE: u32 = 1000;

/// Async client for the bunny.net HTTP API.
///
/// Create one instance per application and reuse it — the underlying
/// `reqwest::Client` manages a connection pool.
pub struct CoreClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    debug: bool,
    debug_reveal_secrets: bool,
    dry_run: bool,
    record_dir: Option<PathBuf>,
    last_request: Mutex<Option<(String, String)>>,
}

impl Clone for CoreClient {
    fn clone(&self) -> Self {
        Self {
            http: self.http.clone(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            debug: self.debug,
            debug_reveal_secrets: self.debug_reveal_secrets,
            dry_run: self.dry_run,
            record_dir: self.record_dir.clone(),
            last_request: Mutex::new(None),
        }
    }
}

impl std::fmt::Debug for CoreClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreClient")
            .field("base_url", &self.base_url)
            .field("debug", &self.debug)
            .field("record_dir", &self.record_dir)
            .finish()
    }
}

impl CoreClient {
    /// Create a client with the production base URL.
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::with_base_url(api_key, DEFAULT_BASE_URL)
    }

    /// Create a client pointing at a custom base URL (useful for tests /
    /// staging environments).
    pub fn with_base_url(api_key: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::new(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
            debug: false,
            debug_reveal_secrets: false,
            dry_run: false,
            record_dir: None,
            last_request: Mutex::new(None),
        }
    }

    /// Enable or disable debug logging of HTTP requests and responses to stderr.
    #[must_use]
    pub fn with_debug(mut self, debug: bool) -> Self {
        self.debug = debug;
        self
    }

    /// When debug is enabled, reveal secret field values in request/response body
    /// logs instead of replacing them with `<set, length=N>`.
    #[must_use]
    pub fn with_debug_reveal_secrets(mut self, reveal: bool) -> Self {
        self.debug_reveal_secrets = reveal;
        self
    }

    /// Preview mutating (POST/PUT/PATCH/DELETE) requests instead of sending
    /// them. Read-only requests (GET/HEAD) are unaffected.
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    /// Enable recording API responses to files in the given directory.
    #[must_use]
    pub fn with_record(mut self, dir: impl Into<PathBuf>) -> Self {
        self.record_dir = Some(dir.into());
        self
    }

    // -----------------------------------------------------------------------
    // Pull Zone endpoints
    // -----------------------------------------------------------------------

    /// List Pull Zones with optional pagination and search.
    ///
    /// `page` is 1-based; defaults to 1. `per_page` defaults to 1000 (the API
    /// maximum). Both are always sent so the API returns a paginated envelope.
    /// Callers with more than 1000 zones must page manually.
    pub async fn list_pull_zones(
        &self,
        page: Option<u32>,
        per_page: Option<u32>,
        search: Option<&str>,
    ) -> Result<PaginatedList<PullZone>> {
        let url = format!("{}/pullzone", self.base_url);
        // Always send pagination params — without them the bunny.net API
        // returns a bare JSON array instead of the paginated envelope.
        let page = page.unwrap_or(1);
        let per_page = per_page.unwrap_or(DEFAULT_PER_PAGE);
        let mut rb = self.auth(self.http.get(&url)).query(&[
            ("page", page.to_string()),
            ("perPage", per_page.to_string()),
        ]);
        if let Some(q) = search {
            rb = rb.query(&[("search", q)]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch a single Pull Zone by its numeric ID.
    pub async fn get_pull_zone(&self, id: i64) -> Result<PullZone> {
        let url = format!("{}/pullzone/{id}", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Create a new Pull Zone.
    pub async fn create_pull_zone(&self, body: &CreatePullZone) -> Result<PullZone> {
        let url = format!("{}/pullzone", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Update an existing Pull Zone.
    ///
    /// The bunny.net API uses `POST` (not `PATCH`) for updates.
    pub async fn update_pull_zone(&self, id: i64, body: &UpdatePullZone) -> Result<PullZone> {
        let url = format!("{}/pullzone/{id}", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Delete a Pull Zone permanently.
    pub async fn delete_pull_zone(&self, id: i64) -> Result<()> {
        let url = format!("{}/pullzone/{id}", self.base_url);
        let rb = self.auth(self.http.delete(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Rotate the token-authentication security key of a Pull Zone.
    ///
    /// This is the key used to sign token-authenticated URLs when
    /// `ZoneSecurityEnabled` is on. The API returns `204 No Content` without
    /// echoing the new key; call [`get_pull_zone`](Self::get_pull_zone)
    /// afterwards to read the freshly-generated `ZoneSecurityKey`.
    pub async fn reset_pull_zone_security_key(&self, id: i64) -> Result<()> {
        let url = format!("{}/pullzone/{id}/resetSecurityKey", self.base_url);
        let rb = self.auth(self.http.post(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Purge the cache for a Pull Zone.
    ///
    /// Pass [`PurgeCache::all()`] to purge everything, or
    /// [`PurgeCache::by_tag()`] to limit the purge to a cache tag.
    pub async fn purge_pull_zone_cache(&self, id: i64, body: &PurgeCache) -> Result<()> {
        let url = format!("{}/pullzone/{id}/purgeCache", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Purge a single URL from the CDN cache.
    ///
    /// This is a global purge — it does not target a specific Pull Zone.
    ///
    /// Set `exact_path` to purge only the exact URL rather than treating it as
    /// a directory prefix, and `is_async` to return immediately without waiting
    /// for the purge to propagate across the edge.
    pub async fn purge_url(&self, url: &str, exact_path: bool, is_async: bool) -> Result<()> {
        let endpoint = format!("{}/purge", self.base_url);
        let mut rb = self.auth(self.http.post(&endpoint)).query(&[("url", url)]);
        if exact_path {
            rb = rb.query(&[("exactPath", "true")]);
        }
        if is_async {
            rb = rb.query(&[("async", "true")]);
        }
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Count the total number of Pull Zones on the account.
    ///
    /// Backs `GET /pullzone/count`.
    pub async fn count_pull_zones(&self) -> Result<PullZoneCount> {
        let url = format!("{}/pullzone/count", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Check whether a Pull Zone name is available before creating one.
    ///
    /// Backs `POST /pullzone/checkavailability`.
    pub async fn check_pull_zone_availability(&self, name: &str) -> Result<ZoneAvailability> {
        let url = format!("{}/pullzone/checkavailability", self.base_url);
        let rb = self
            .auth(self.http.post(&url))
            .json(&serde_json::json!({ "Name": name }));
        let response = self.send(rb).await?;
        self.handle_availability_response(response).await
    }

    // -----------------------------------------------------------------------
    // Pull Zone hostname & SSL endpoints
    // -----------------------------------------------------------------------

    /// Add a custom hostname to a Pull Zone.
    pub async fn add_hostname(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/addHostname", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Remove a custom hostname from a Pull Zone.
    pub async fn remove_hostname(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/removeHostname", self.base_url);
        let rb = self.auth(self.http.delete(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Load a free Let's Encrypt certificate for a hostname.
    pub async fn load_free_certificate(&self, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/loadFreeCertificate", self.base_url);
        let rb = self
            .auth(self.http.get(&url))
            .query(&[("hostname", hostname)]);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Set Force SSL on a hostname.
    pub async fn set_force_ssl(&self, id: i64, hostname: &str, force_ssl: bool) -> Result<()> {
        let url = format!("{}/pullzone/{id}/setForceSSL", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname,
            "ForceSSL": force_ssl
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Add a custom SSL certificate to a Pull Zone hostname.
    ///
    /// Both `certificate` and `private_key` must be Base64-encoded PEM strings
    /// as required by the bunny.net API.
    pub async fn add_certificate(
        &self,
        id: i64,
        hostname: &str,
        certificate: &str,
        private_key: &str,
    ) -> Result<()> {
        let url = format!("{}/pullzone/{id}/addCertificate", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname,
            "Certificate": certificate,
            "CertificateKey": private_key
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Remove the SSL certificate from a Pull Zone hostname.
    pub async fn remove_certificate(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/removeCertificate", self.base_url);
        let rb = self.auth(self.http.delete(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Switch the private-key algorithm (RSA/EC) of a Pull Zone hostname's
    /// certificate.
    ///
    /// Backs `POST /pullzone/{id}/updatePrivateKeyType`. The wire body carries
    /// `UseEcKey` — `true` requests an elliptic-curve key, `false` an RSA key.
    pub async fn update_private_key_type(
        &self,
        id: i64,
        hostname: &str,
        key_type: PullZonePrivateKeyType,
    ) -> Result<()> {
        let url = format!("{}/pullzone/{id}/updatePrivateKeyType", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname,
            "UseEcKey": key_type.use_ec_key()
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Request an SSL certificate for a hostname whose DNS is hosted outside
    /// bunny.net.
    ///
    /// Backs `POST /pullzone/requestExternalDnsCertificate`. Returns the DNS
    /// validation records the caller must publish at their external DNS provider
    /// before calling [`Self::complete_external_dns_certificate`].
    pub async fn request_external_dns_certificate(
        &self,
        hostname: &str,
    ) -> Result<Vec<ExternalDnsCertificateRecord>> {
        let url = format!("{}/pullzone/requestExternalDnsCertificate", self.base_url);
        let rb = self
            .auth(self.http.post(&url))
            .query(&[("hostname", hostname)]);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Complete external-DNS certificate issuance once the validation records
    /// from [`Self::request_external_dns_certificate`] have been published.
    ///
    /// Backs `POST /pullzone/completeExternalDnsCertificate`.
    pub async fn complete_external_dns_certificate(&self, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/completeExternalDnsCertificate", self.base_url);
        let rb = self
            .auth(self.http.post(&url))
            .query(&[("hostname", hostname)]);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    // -----------------------------------------------------------------------
    // Pull Zone access-control endpoints
    // -----------------------------------------------------------------------

    /// Add an allowed referrer to a Pull Zone.
    pub async fn add_allowed_referrer(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/addAllowedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Remove an allowed referrer from a Pull Zone.
    pub async fn remove_allowed_referrer(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/removeAllowedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Add a blocked referrer to a Pull Zone.
    pub async fn add_blocked_referrer(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/addBlockedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Remove a blocked referrer from a Pull Zone.
    pub async fn remove_blocked_referrer(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/removeBlockedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Add a blocked IP to a Pull Zone.
    pub async fn add_blocked_ip(&self, id: i64, ip: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/addBlockedIp", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "BlockedIp": ip
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Remove a blocked IP from a Pull Zone.
    pub async fn remove_blocked_ip(&self, id: i64, ip: &str) -> Result<()> {
        let url = format!("{}/pullzone/{id}/removeBlockedIp", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "BlockedIp": ip
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    // -----------------------------------------------------------------------
    // Pull Zone edge rule endpoints
    // -----------------------------------------------------------------------

    /// Create or update an edge rule on a Pull Zone (upsert by Guid).
    pub async fn add_or_update_edge_rule(
        &self,
        pull_zone_id: i64,
        body: &super::types::AddOrUpdateEdgeRule,
    ) -> Result<()> {
        let url = format!(
            "{}/pullzone/{pull_zone_id}/edgerules/addOrUpdate",
            self.base_url
        );
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Delete an edge rule from a Pull Zone.
    pub async fn delete_edge_rule(&self, pull_zone_id: i64, edge_rule_id: &str) -> Result<()> {
        let url = format!(
            "{}/pullzone/{pull_zone_id}/edgerules/{edge_rule_id}",
            self.base_url
        );
        let rb = self.auth(self.http.delete(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Enable or disable an edge rule on a Pull Zone.
    pub async fn set_edge_rule_enabled(
        &self,
        pull_zone_id: i64,
        edge_rule_id: &str,
        enabled: bool,
    ) -> Result<()> {
        let url = format!(
            "{}/pullzone/{pull_zone_id}/edgerules/{edge_rule_id}/setEdgeRuleEnabled",
            self.base_url
        );
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Id": pull_zone_id,
            "Value": enabled
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    // -----------------------------------------------------------------------
    // Storage Zone endpoints
    // -----------------------------------------------------------------------

    /// List Storage Zones with optional pagination, search, and deleted filter.
    ///
    /// `page` is 1-based; defaults to 1. `per_page` defaults to 1000 (the API
    /// maximum). Both are always sent so the API returns a paginated envelope.
    pub async fn list_storage_zones(
        &self,
        page: Option<u32>,
        per_page: Option<u32>,
        search: Option<&str>,
        include_deleted: Option<bool>,
    ) -> Result<PaginatedList<StorageZone>> {
        let url = format!("{}/storagezone", self.base_url);
        let page = page.unwrap_or(1);
        let per_page = per_page.unwrap_or(DEFAULT_PER_PAGE);
        let mut rb = self.auth(self.http.get(&url)).query(&[
            ("page", page.to_string()),
            ("perPage", per_page.to_string()),
        ]);
        if let Some(q) = search {
            rb = rb.query(&[("search", q)]);
        }
        if let Some(deleted) = include_deleted {
            rb = rb.query(&[("includeDeleted", deleted.to_string())]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch a single Storage Zone by its numeric ID.
    pub async fn get_storage_zone(&self, id: i64) -> Result<StorageZone> {
        let url = format!("{}/storagezone/{id}", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Create a new Storage Zone.
    pub async fn create_storage_zone(&self, body: &CreateStorageZone) -> Result<StorageZone> {
        let url = format!("{}/storagezone", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Update an existing Storage Zone.
    ///
    /// The bunny.net API uses `POST` (not `PATCH`) for updates and returns 204.
    pub async fn update_storage_zone(&self, id: i64, body: &UpdateStorageZone) -> Result<()> {
        let url = format!("{}/storagezone/{id}", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Delete a Storage Zone permanently.
    ///
    /// `delete_linked_pull_zones` controls the destructive `deleteLinkedPullZones`
    /// query parameter. **The upstream default is `true`** — omitting the param
    /// (i.e. passing `None`) makes bunny.net delete every pull zone linked to the
    /// storage zone. Pass `Some(false)` to keep the linked pull zones, or
    /// `Some(true)` to be explicit about the destructive behaviour. The value is
    /// always sent when provided so the intent is recorded in the request.
    pub async fn delete_storage_zone(
        &self,
        id: i64,
        delete_linked_pull_zones: Option<bool>,
    ) -> Result<()> {
        let url = format!("{}/storagezone/{id}", self.base_url);
        let mut rb = self.auth(self.http.delete(&url));
        if let Some(delete_linked) = delete_linked_pull_zones {
            rb = rb.query(&[("deleteLinkedPullZones", delete_linked.to_string())]);
        }
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Rotate the primary password (access key) of a Storage Zone.
    ///
    /// The API returns `204 No Content` and does **not** echo the new password;
    /// call [`get_storage_zone`](Self::get_storage_zone) afterwards to read the
    /// freshly-generated credential.
    pub async fn reset_storage_zone_password(&self, id: i64) -> Result<()> {
        let url = format!("{}/storagezone/{id}/resetPassword", self.base_url);
        let rb = self.auth(self.http.post(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Rotate the read-only password of a Storage Zone.
    ///
    /// Note: unlike the primary reset, this endpoint takes the storage zone `id`
    /// as a **query parameter** (`?id=`), not a path segment. The API returns
    /// `204 No Content`; re-fetch the zone to read the new read-only password.
    pub async fn reset_storage_zone_read_only_password(&self, id: i64) -> Result<()> {
        let url = format!("{}/storagezone/resetReadOnlyPassword", self.base_url);
        let rb = self
            .auth(self.http.post(&url))
            .query(&[("id", id.to_string())]);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// List the storage regions available for creating Storage Zones.
    ///
    /// Backs `GET /storagezone/regions`.
    pub async fn list_storage_zone_regions(&self) -> Result<Vec<StorageRegion>> {
        let url = format!("{}/storagezone/regions", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch egress statistics for a Storage Zone.
    ///
    /// Backs `GET /storagezone/{id}/statistics/egress`. `date_from` / `date_to`
    /// bound the window; `hourly` switches to per-hour buckets.
    pub async fn get_storage_zone_egress_statistics(
        &self,
        id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
        hourly: bool,
    ) -> Result<StorageZoneEgressStatistics> {
        let url = format!("{}/storagezone/{id}/statistics/egress", self.base_url);
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        if hourly {
            rb = rb.query(&[("hourly", "true")]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Check whether a Storage Zone name is available before creating one.
    ///
    /// Backs `POST /storagezone/checkavailability`.
    pub async fn check_storage_zone_availability(&self, name: &str) -> Result<ZoneAvailability> {
        let url = format!("{}/storagezone/checkavailability", self.base_url);
        let rb = self
            .auth(self.http.post(&url))
            .json(&serde_json::json!({ "Name": name }));
        let response = self.send(rb).await?;
        self.handle_availability_response(response).await
    }

    // -----------------------------------------------------------------------
    // DNS Zone endpoints
    // -----------------------------------------------------------------------

    /// List DNS Zones with optional pagination and search.
    pub async fn list_dns_zones(
        &self,
        page: Option<u32>,
        per_page: Option<u32>,
        search: Option<&str>,
    ) -> Result<PaginatedList<DnsZone>> {
        let url = format!("{}/dnszone", self.base_url);
        let page = page.unwrap_or(1);
        let per_page = per_page.unwrap_or(DEFAULT_PER_PAGE);
        let mut rb = self.auth(self.http.get(&url)).query(&[
            ("page", page.to_string()),
            ("perPage", per_page.to_string()),
        ]);
        if let Some(q) = search {
            rb = rb.query(&[("search", q)]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch a single DNS Zone by its numeric ID.
    pub async fn get_dns_zone(&self, id: i64) -> Result<DnsZone> {
        let url = format!("{}/dnszone/{id}", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Create a new DNS Zone.
    pub async fn create_dns_zone(&self, body: &CreateDnsZone) -> Result<DnsZone> {
        let url = format!("{}/dnszone", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Update an existing DNS Zone.
    pub async fn update_dns_zone(&self, id: i64, body: &UpdateDnsZone) -> Result<DnsZone> {
        let url = format!("{}/dnszone/{id}", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Delete a DNS Zone permanently.
    pub async fn delete_dns_zone(&self, id: i64) -> Result<()> {
        let url = format!("{}/dnszone/{id}", self.base_url);
        let rb = self.auth(self.http.delete(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Export a DNS zone as a BIND zone file (plain text).
    pub async fn export_dns_zone(&self, id: i64) -> Result<String> {
        let url = format!("{}/dnszone/{id}/export", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        let (status, bytes) = self.read_body(response).await?;
        if status.is_success() {
            return Ok(String::from_utf8_lossy(&bytes).into_owned());
        }
        Err(self.extract_api_error(status, &bytes))
    }

    /// Import DNS records from a BIND zone file.
    ///
    /// `zone_file` is the raw BIND zone file content (plain text). The bunny.net
    /// API accepts the file as multipart/form-data; we send it as the `file` part.
    pub async fn import_dns_zone(&self, id: i64, zone_file: &str) -> Result<DnsImportResult> {
        use reqwest::header::CONTENT_TYPE;
        let url = format!("{}/dnszone/{id}/import", self.base_url);
        // Build a minimal multipart body manually: bunny.net expects a field named "file".
        let boundary = format!(
            "HoppyBoundary{:016x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"zone.txt\"\r\nContent-Type: text/plain\r\n\r\n{zone_file}\r\n--{boundary}--\r\n"
        );
        let content_type = format!("multipart/form-data; boundary={boundary}");
        let rb = self
            .auth(self.http.post(&url))
            .header(CONTENT_TYPE, content_type)
            .body(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    // -----------------------------------------------------------------------
    // DNSSEC endpoints
    // -----------------------------------------------------------------------

    /// Enable DNSSEC on a DNS zone.
    ///
    /// Returns the DS record details (digest, key tag, algorithm, etc.) that
    /// must be configured at the domain registrar to complete DNSSEC setup.
    pub async fn enable_dns_zone_dnssec(&self, id: i64) -> Result<DnsSecDsRecord> {
        let url = format!("{}/dnszone/{id}/dnssec", self.base_url);
        let rb = self.auth(self.http.post(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Disable DNSSEC on a DNS zone.
    ///
    /// Disabling DNSSEC while DS records remain at the registrar will break
    /// resolution — the caller is expected to remove the DS records first.
    pub async fn disable_dns_zone_dnssec(&self, id: i64) -> Result<DnsSecDsRecord> {
        let url = format!("{}/dnszone/{id}/dnssec", self.base_url);
        let rb = self.auth(self.http.delete(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    // -----------------------------------------------------------------------
    // DNS Zone wildcard certificate endpoint
    // -----------------------------------------------------------------------

    /// Issue a free wildcard TLS certificate for a DNS zone.
    ///
    /// The zone must be properly delegated to bunny.net nameservers for the
    /// DNS-01 challenge to succeed (wildcard certificates require DNS-01).
    /// Returns `()` because the API returns an empty 200 response on success.
    pub async fn issue_dns_zone_wildcard_certificate(&self, zone_id: i64) -> Result<()> {
        let url = format!("{}/dnszone/{zone_id}/certificate/issue", self.base_url);
        let rb = self.auth(self.http.post(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    // -----------------------------------------------------------------------
    // DNS Record scan endpoints
    // -----------------------------------------------------------------------

    /// Trigger a background scan for pre-existing DNS records.
    ///
    /// The request body must specify either an existing zone (`zone_id`) or a
    /// raw `domain` (for pre-zone-creation scenarios), but not both. Returns
    /// the scan job id and initial status; results are fetched separately
    /// via [`Self::get_dns_zone_record_scan`].
    pub async fn trigger_dns_record_scan(
        &self,
        body: &TriggerDnsRecordScan,
    ) -> Result<DnsRecordScanTrigger> {
        let url = format!("{}/dnszone/records/scan", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch the latest DNS record scan job for a zone.
    pub async fn get_dns_zone_record_scan(&self, zone_id: i64) -> Result<DnsRecordScanResult> {
        let url = format!("{}/dnszone/{zone_id}/records/scan", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    // -----------------------------------------------------------------------
    // DNS Record endpoints
    // -----------------------------------------------------------------------

    /// Add a DNS record to a zone.
    ///
    /// Note: bunny.net uses `PUT` (not `POST`) for record creation.
    pub async fn add_dns_record(&self, zone_id: i64, body: &AddDnsRecord) -> Result<DnsRecord> {
        let url = format!("{}/dnszone/{zone_id}/records", self.base_url);
        let rb = self.auth(self.http.put(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Update a DNS record.
    pub async fn update_dns_record(
        &self,
        zone_id: i64,
        record_id: i64,
        body: &UpdateDnsRecord,
    ) -> Result<()> {
        let url = format!("{}/dnszone/{zone_id}/records/{record_id}", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Delete a DNS record.
    pub async fn delete_dns_record(&self, zone_id: i64, record_id: i64) -> Result<()> {
        let url = format!("{}/dnszone/{zone_id}/records/{record_id}", self.base_url);
        let rb = self.auth(self.http.delete(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// List the records in a DNS zone via the dedicated records endpoint.
    ///
    /// Backs `GET /dnszone/{zoneId}/records` (new in the July 2026 spec).
    /// `page` is 1-based (defaults to 1); `per_page` defaults to 1000 (the API
    /// maximum). Unlike projecting `Records` out of `GET /dnszone/{id}`, this
    /// endpoint returns a paginated envelope.
    pub async fn list_dns_zone_records(
        &self,
        zone_id: i64,
        page: Option<u32>,
        per_page: Option<u32>,
    ) -> Result<PaginatedList<DnsRecord>> {
        let url = format!("{}/dnszone/{zone_id}/records", self.base_url);
        let page = page.unwrap_or(1);
        let per_page = per_page.unwrap_or(DEFAULT_PER_PAGE);
        let rb = self.auth(self.http.get(&url)).query(&[
            ("page", page.to_string()),
            ("perPage", per_page.to_string()),
        ]);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Check whether a DNS zone (domain) is available before creating one.
    ///
    /// Backs `POST /dnszone/checkavailability`.
    pub async fn check_dns_zone_availability(&self, name: &str) -> Result<ZoneAvailability> {
        let url = format!("{}/dnszone/checkavailability", self.base_url);
        let rb = self
            .auth(self.http.post(&url))
            .json(&serde_json::json!({ "Name": name }));
        let response = self.send(rb).await?;
        self.handle_availability_response(response).await
    }

    // -----------------------------------------------------------------------
    // Video Library endpoints
    // -----------------------------------------------------------------------

    /// List Video Libraries with optional pagination and search.
    pub async fn list_video_libraries(
        &self,
        page: Option<u32>,
        per_page: Option<u32>,
        search: Option<&str>,
    ) -> Result<PaginatedList<VideoLibrary>> {
        let url = format!("{}/videolibrary", self.base_url);
        let page = page.unwrap_or(1);
        let per_page = per_page.unwrap_or(DEFAULT_PER_PAGE);
        let mut rb = self.auth(self.http.get(&url)).query(&[
            ("page", page.to_string()),
            ("perPage", per_page.to_string()),
        ]);
        if let Some(q) = search {
            rb = rb.query(&[("search", q)]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch a single Video Library by its numeric ID.
    pub async fn get_video_library(&self, id: i64) -> Result<VideoLibrary> {
        let url = format!("{}/videolibrary/{id}", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Create a new Video Library.
    pub async fn create_video_library(&self, body: &CreateVideoLibrary) -> Result<VideoLibrary> {
        let url = format!("{}/videolibrary", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Update an existing Video Library.
    ///
    /// The bunny.net API uses `POST` (not `PATCH`) for updates and returns 200.
    pub async fn update_video_library(
        &self,
        id: i64,
        body: &UpdateVideoLibrary,
    ) -> Result<VideoLibrary> {
        let url = format!("{}/videolibrary/{id}", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Delete a Video Library permanently.
    pub async fn delete_video_library(&self, id: i64) -> Result<()> {
        let url = format!("{}/videolibrary/{id}", self.base_url);
        let rb = self.auth(self.http.delete(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Rotate the API key of a Video Library.
    ///
    /// The API returns `204 No Content` without echoing the new key; call
    /// [`get_video_library`](Self::get_video_library) afterwards to read the
    /// freshly-generated `ApiKey`.
    pub async fn reset_video_library_api_key(&self, id: i64) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/resetApiKey", self.base_url);
        let rb = self.auth(self.http.post(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Rotate the read-only API key of a Video Library.
    ///
    /// The API returns `204 No Content`; re-fetch the library to read the new
    /// `ReadOnlyApiKey`.
    pub async fn reset_video_library_read_only_api_key(&self, id: i64) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/resetReadOnlyApiKey", self.base_url);
        let rb = self.auth(self.http.post(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    // -----------------------------------------------------------------------
    // Video Library referrer / watermark / languages endpoints
    // -----------------------------------------------------------------------

    /// Add a hostname to a Video Library's allowed-referrer list.
    pub async fn add_video_library_allowed_referrer(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/addAllowedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Remove a hostname from a Video Library's allowed-referrer list.
    pub async fn remove_video_library_allowed_referrer(
        &self,
        id: i64,
        hostname: &str,
    ) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/removeAllowedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Add a hostname to a Video Library's blocked-referrer list.
    pub async fn add_video_library_blocked_referrer(&self, id: i64, hostname: &str) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/addBlockedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Remove a hostname from a Video Library's blocked-referrer list.
    pub async fn remove_video_library_blocked_referrer(
        &self,
        id: i64,
        hostname: &str,
    ) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/removeBlockedReferrer", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(&serde_json::json!({
            "Hostname": hostname
        }));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Upload (set) the watermark image for a Video Library.
    ///
    /// `body` can be any type that converts into a [`reqwest::Body`],
    /// including a `tokio::fs::File` wrapped via `reqwest::Body::wrap_stream`
    /// so the image is streamed rather than buffered in memory.
    pub async fn set_video_library_watermark(
        &self,
        id: i64,
        body: impl Into<reqwest::Body>,
    ) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/watermark", self.base_url);
        let rb = self
            .auth(self.http.put(&url))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(body);
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// Delete the watermark image from a Video Library.
    pub async fn delete_video_library_watermark(&self, id: i64) -> Result<()> {
        let url = format!("{}/videolibrary/{id}/watermark", self.base_url);
        let rb = self.auth(self.http.delete(&url));
        let response = self.send(rb).await?;
        self.handle_empty_response(response).await
    }

    /// List the languages supported by the Stream player / transcription.
    ///
    /// `GET /videolibrary/languages` returns a bare JSON array of
    /// [`VideoLanguage`] entries.
    pub async fn list_video_library_languages(&self) -> Result<Vec<VideoLanguage>> {
        let url = format!("{}/videolibrary/languages", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    // -----------------------------------------------------------------------
    // Billing / account endpoints
    // -----------------------------------------------------------------------

    /// Fetch account billing details including balance and monthly charges.
    ///
    /// A successful response confirms that the API key is valid and returns
    /// the current account financial summary.
    pub async fn get_billing(&self) -> Result<BillingDetails> {
        let url = format!("{}/billing", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    // -----------------------------------------------------------------------
    // Account / admin endpoints (iter-75)
    // -----------------------------------------------------------------------

    /// List the account's API keys.
    ///
    /// Backs `GET /apikey`. `page` is 1-based; both `page` and `per_page` are
    /// always sent so the API returns a paginated envelope. Key values are
    /// returned verbatim — the caller is responsible for redacting them.
    pub async fn list_api_keys(
        &self,
        page: Option<u32>,
        per_page: Option<u32>,
    ) -> Result<PaginatedList<ApiKey>> {
        let url = format!("{}/apikey", self.base_url);
        let page = page.unwrap_or(1);
        let per_page = per_page.unwrap_or(DEFAULT_PER_PAGE);
        let rb = self.auth(self.http.get(&url)).query(&[
            ("page", page.to_string()),
            ("perPage", per_page.to_string()),
        ]);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// List the account's scoped API keys (metadata only, never the keys).
    ///
    /// Backs `GET /apikey/scoped`. Like the other scoped-key calls it needs the
    /// account API key, or a scoped key with `GlobalAllow`; any other scoped
    /// key gets `401`.
    pub async fn list_scoped_api_keys(
        &self,
        page: Option<u32>,
        per_page: Option<u32>,
    ) -> Result<PaginatedList<ScopedApiKey>> {
        let url = format!("{}/apikey/scoped", self.base_url);
        let page = page.unwrap_or(1);
        let per_page = per_page.unwrap_or(DEFAULT_PER_PAGE);
        let rb = self.auth(self.http.get(&url)).query(&[
            ("page", page.to_string()),
            ("perPage", per_page.to_string()),
        ]);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch one scoped API key's metadata.
    ///
    /// Backs `GET /apikey/scoped/{id}`.
    pub async fn get_scoped_api_key(&self, id: &str) -> Result<ScopedApiKey> {
        let url = self.scoped_key_url(id);
        let response = self.send(self.auth(self.http.get(&url))).await?;
        self.handle_response(response).await
    }

    /// List the resource types and permissions a scoped key can be granted,
    /// keyed by resource type.
    ///
    /// Backs `GET /apikey/scoped/permissions`.
    pub async fn list_scoped_api_key_permissions(
        &self,
    ) -> Result<BTreeMap<String, ScopedResourceType>> {
        let url = format!("{}/apikey/scoped/permissions", self.base_url);
        let response = self.send(self.auth(self.http.get(&url))).await?;
        self.handle_response(response).await
    }

    /// Create a scoped API key. The response is the only place the key itself
    /// is ever returned.
    ///
    /// Backs `POST /apikey/scoped`.
    pub async fn create_scoped_api_key(
        &self,
        body: &CreateScopedApiKey,
    ) -> Result<CreatedScopedApiKey> {
        let url = format!("{}/apikey/scoped", self.base_url);
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Create a new scoped API key from an existing one; the source key keeps
    /// working.
    ///
    /// Backs `POST /apikey/scoped/{id}/copy`.
    pub async fn copy_scoped_api_key(
        &self,
        id: &str,
        body: &CopyScopedApiKey,
    ) -> Result<CreatedScopedApiKey> {
        let url = format!("{}/copy", self.scoped_key_url(id));
        let rb = self.auth(self.http.post(&url)).json(body);
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Revoke a scoped API key.
    ///
    /// Backs `DELETE /apikey/scoped/{id}`.
    pub async fn delete_scoped_api_key(&self, id: &str) -> Result<()> {
        let url = self.scoped_key_url(id);
        let response = self.send(self.auth(self.http.delete(&url))).await?;
        self.handle_empty_response(response).await
    }

    fn scoped_key_url(&self, id: &str) -> String {
        format!(
            "{}/apikey/scoped/{}",
            self.base_url,
            urlencoding::encode(id)
        )
    }

    /// Fetch the per-pull-zone billing summary for the current month.
    ///
    /// Backs `GET /billing/summary`.
    pub async fn get_billing_summary(&self) -> Result<Vec<BillingSummaryEntry>> {
        let url = format!("{}/billing/summary", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// List the account's payment requests (open and settled).
    ///
    /// Backs `GET /billing/payment-requests`.
    pub async fn list_payment_requests(&self) -> Result<Vec<PaymentRequest>> {
        let url = format!("{}/billing/payment-requests", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Download a billing-record invoice PDF, streaming the response body into
    /// `writer` chunk-by-chunk instead of buffering the whole payload.
    ///
    /// Backs `GET /billing/summary/{billingRecordId}/pdf`. Returns the number
    /// of bytes written. On a non-success status the (small) error body is
    /// buffered so the usual [`ApiError`] can be parsed and surfaced.
    pub async fn download_billing_invoice_pdf<W>(
        &self,
        billing_record_id: i64,
        writer: &mut W,
    ) -> Result<u64>
    where
        W: std::io::Write,
    {
        let url = format!("{}/billing/summary/{billing_record_id}/pdf", self.base_url);
        let rb = self.auth(self.http.get(&url));
        self.stream_to_writer(rb, writer).await
    }

    /// Download a payment-request invoice PDF, streaming the response body into
    /// `writer` chunk-by-chunk instead of buffering the whole payload.
    ///
    /// Backs `GET /billing/payment-request-invoice/{id}/pdf`. Returns the
    /// number of bytes written.
    pub async fn download_payment_request_pdf<W>(&self, id: i64, writer: &mut W) -> Result<u64>
    where
        W: std::io::Write,
    {
        let url = format!("{}/billing/payment-request-invoice/{id}/pdf", self.base_url);
        let rb = self.auth(self.http.get(&url));
        self.stream_to_writer(rb, writer).await
    }

    /// Download a billing record's document from its pre-signed
    /// `DocumentDownloadUrl` (see [`BillingRecord::document_download_url`]),
    /// streaming the response body into `writer` chunk-by-chunk. Covers
    /// record types (e.g. top-ups) for which `download_billing_invoice_pdf`
    /// (`/billing/summary/{id}/pdf`) 404s.
    ///
    /// **Security:** `url` lives on `billing.b-cdn.net`, a different host
    /// than the rest of this client's requests, and carries its own
    /// short-lived `token`/`expires` query parameters. Unlike every other
    /// method on this client, the request built here deliberately does
    /// *not* go through [`Self::auth`] / [`Self::send`] — sending the
    /// `AccessKey` header to a third-party host would leak the API key, and
    /// `send`'s `--debug` logging prints the full request URL (query string
    /// included), which would print the token. This method never logs the
    /// query string, with or without `--debug`.
    ///
    /// [`BillingRecord`]: super::types::BillingRecord
    pub async fn download_billing_record_document<W>(
        &self,
        url: &str,
        writer: &mut W,
    ) -> Result<u64>
    where
        W: std::io::Write,
    {
        let rb = self.http.get(url);
        let request = rb.build().context("failed to build request")?;
        if self.debug {
            eprintln!(
                ">> {} {}",
                request.method(),
                redact_query_string(request.url())
            );
        }
        // reqwest errors embed the request URL (query string — and thus the
        // token — included) in their Display; strip it before it can reach
        // an error chain that gets printed.
        let mut response = self
            .http
            .execute(request)
            .await
            .map_err(reqwest::Error::without_url)
            .context("HTTP request failed")?;
        let status = response.status();
        if self.debug {
            eprintln!("<< {status}");
        }
        if !status.is_success() {
            // Error bodies are small — buffer to parse the structured error.
            // The response body comes from the server, not the request URL,
            // so it carries no risk of echoing the token.
            let bytes = response
                .bytes()
                .await
                .map_err(reqwest::Error::without_url)
                .context("failed to read response body")?;
            if self.debug {
                eprintln!(
                    "<<< {}",
                    format_debug_body(&bytes, self.debug_reveal_secrets)
                );
            }
            return Err(self.extract_api_error(status, &bytes));
        }

        let mut total: u64 = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)
            .context("failed to read response chunk")?
        {
            writer
                .write_all(&chunk)
                .context("failed to write downloaded chunk")?;
            total += chunk.len() as u64;
        }
        writer.flush().context("failed to flush writer")?;
        Ok(total)
    }

    /// List the core CDN edge regions with per-region pricing.
    ///
    /// Backs `GET /region` (distinct from the containers `/regions` endpoint).
    pub async fn list_regions(&self) -> Result<Vec<Region>> {
        let url = format!("{}/region", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// List the countries bunny.net recognises, including their ISO codes.
    ///
    /// Backs `GET /country`. Useful as the source of valid values for
    /// pull-zone country-blocking filters.
    pub async fn list_countries(&self) -> Result<Vec<Country>> {
        let url = format!("{}/country", self.base_url);
        let rb = self.auth(self.http.get(&url));
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Run a global cross-resource search.
    ///
    /// Backs `GET /search`. `from` is the result offset and `size` the page
    /// size; both are optional and defaulted server-side when omitted.
    pub async fn search(
        &self,
        query: &str,
        from: Option<i32>,
        size: Option<i32>,
    ) -> Result<SearchResults> {
        let url = format!("{}/search", self.base_url);
        let mut rb = self.auth(self.http.get(&url)).query(&[("search", query)]);
        if let Some(v) = from {
            rb = rb.query(&[("from", v.to_string())]);
        }
        if let Some(v) = size {
            rb = rb.query(&[("size", v.to_string())]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch the user audit log for a given date.
    ///
    /// Backs `GET /user/audit/{date}`. `date` is passed through verbatim as the
    /// API expects it (ISO 8601, e.g. `2026-07-01`). See [`UserAuditQuery`] for
    /// the filter/pagination parameters.
    pub async fn get_user_audit(
        &self,
        date: &str,
        query: &UserAuditQuery,
    ) -> Result<UserAuditLogList> {
        let encoded = urlencoding::encode(date);
        let url = format!("{}/user/audit/{encoded}", self.base_url);
        let mut rb = self.auth(self.http.get(&url));
        for v in &query.product {
            rb = rb.query(&[("Product", v)]);
        }
        for v in &query.resource_type {
            rb = rb.query(&[("ResourceType", v)]);
        }
        for v in &query.resource_id {
            rb = rb.query(&[("ResourceId", v)]);
        }
        for v in &query.actor_id {
            rb = rb.query(&[("ActorId", v)]);
        }
        if let Some(order) = query.order {
            rb = rb.query(&[("Order", order.as_query_value())]);
        }
        if let Some(token) = &query.continuation_token {
            rb = rb.query(&[("ContinuationToken", token)]);
        }
        if let Some(limit) = query.limit {
            rb = rb.query(&[("Limit", limit.to_string())]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    // -----------------------------------------------------------------------
    // Statistics endpoints
    // -----------------------------------------------------------------------

    /// Fetch account-level statistics.
    ///
    /// See [`StatisticsQuery`] for the full set of filters and chart-series
    /// selectors accepted by `GET /statistics`.
    pub async fn get_statistics(&self, query: &StatisticsQuery<'_>) -> Result<AccountStatistics> {
        let url = format!("{}/statistics", self.base_url);
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = query.date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = query.date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        if let Some(v) = query.pull_zone {
            rb = rb.query(&[("pullZone", v.to_string())]);
        }
        if let Some(v) = query.server_zone_id {
            rb = rb.query(&[("serverZoneId", v.to_string())]);
        }
        if query.hourly {
            rb = rb.query(&[("hourly", "true")]);
        }
        if query.load_errors {
            rb = rb.query(&[("loadErrors", "true")]);
        }
        if query.load_origin_response_times {
            rb = rb.query(&[("loadOriginResponseTimes", "true")]);
        }
        if query.load_origin_traffic {
            rb = rb.query(&[("loadOriginTraffic", "true")]);
        }
        if query.load_requests_served {
            rb = rb.query(&[("loadRequestsServed", "true")]);
        }
        if query.load_bandwidth_used {
            rb = rb.query(&[("loadBandwidthUsed", "true")]);
        }
        if query.load_origin_shield_bandwidth {
            rb = rb.query(&[("loadOriginShieldBandwidth", "true")]);
        }
        if query.load_geographic_traffic_distribution {
            rb = rb.query(&[("loadGeographicTrafficDistribution", "true")]);
        }
        if query.load_user_balance_history {
            rb = rb.query(&[("loadUserBalanceHistory", "true")]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch statistics for a Storage Zone.
    pub async fn get_storage_zone_statistics(
        &self,
        id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
    ) -> Result<StorageZoneStatistics> {
        let url = format!("{}/storagezone/{id}/statistics", self.base_url);
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch statistics for a DNS Zone.
    pub async fn get_dns_zone_statistics(
        &self,
        id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
    ) -> Result<DnsZoneStatistics> {
        let url = format!("{}/dnszone/{id}/statistics", self.base_url);
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch optimizer statistics for a Pull Zone.
    pub async fn get_pull_zone_optimizer_statistics(
        &self,
        pull_zone_id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
        hourly: bool,
    ) -> Result<OptimizerStatistics> {
        let url = format!(
            "{}/pullzone/{pull_zone_id}/optimizer/statistics",
            self.base_url
        );
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        if hourly {
            rb = rb.query(&[("hourly", "true")]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch origin shield queue statistics for a Pull Zone.
    pub async fn get_pull_zone_origin_shield_statistics(
        &self,
        pull_zone_id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
        hourly: bool,
    ) -> Result<OriginShieldQueueStatistics> {
        let url = format!(
            "{}/pullzone/{pull_zone_id}/originshield/queuestatistics",
            self.base_url
        );
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        if hourly {
            rb = rb.query(&[("hourly", "true")]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch SafeHop statistics for a Pull Zone.
    pub async fn get_pull_zone_safehop_statistics(
        &self,
        pull_zone_id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
        hourly: bool,
    ) -> Result<SafeHopStatistics> {
        let url = format!(
            "{}/pullzone/{pull_zone_id}/safehop/statistics",
            self.base_url
        );
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        if hourly {
            rb = rb.query(&[("hourly", "true")]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch DRM statistics for a Video Library.
    pub async fn get_video_library_drm_statistics(
        &self,
        id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
    ) -> Result<VideoLibraryDrmStatistics> {
        let url = format!("{}/videolibrary/{id}/drm/statistics", self.base_url);
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    /// Fetch transcribing statistics for a Video Library.
    pub async fn get_video_library_transcribing_statistics(
        &self,
        id: i64,
        date_from: Option<&str>,
        date_to: Option<&str>,
    ) -> Result<VideoLibraryTranscribingStatistics> {
        let url = format!(
            "{}/videolibrary/{id}/transcribing/statistics",
            self.base_url
        );
        let mut rb = self.auth(self.http.get(&url));
        if let Some(v) = date_from {
            rb = rb.query(&[("dateFrom", v)]);
        }
        if let Some(v) = date_to {
            rb = rb.query(&[("dateTo", v)]);
        }
        let response = self.send(rb).await?;
        self.handle_response(response).await
    }

    // -----------------------------------------------------------------------
    // Internal helpers
    // -----------------------------------------------------------------------

    /// Execute a prepared request, logging method and URL before sending when
    /// debug mode is enabled.
    ///
    /// Only method and URL are logged — the `AccessKey` header value is never
    /// included. Status and body are logged by [`read_body`].
    ///
    /// [`read_body`]: CoreClient::read_body
    async fn send(&self, rb: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let request = rb.build().context("failed to build request")?;
        if self.debug {
            eprintln!(">> {} {}", request.method(), request.url());
            print_debug_request_body(&request, self.debug_reveal_secrets);
        }
        capture_request(
            &self.last_request,
            request.method().as_ref(),
            request.url().path(),
        );
        check_dry_run(&request, self.dry_run, self.debug_reveal_secrets)?;
        self.http
            .execute(request)
            .await
            .context("HTTP request failed")
    }

    fn auth(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        rb.header("AccessKey", &self.api_key)
            .header(header::ACCEPT, "application/json")
    }

    /// Read the response body, logging status and body when debug is enabled.
    async fn read_body(&self, response: reqwest::Response) -> Result<(StatusCode, bytes::Bytes)> {
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .context("failed to read response body")?;
        if self.debug {
            eprintln!("<< {status}");
            eprintln!(
                "<<< {}",
                format_debug_body(&bytes, self.debug_reveal_secrets)
            );
        }
        maybe_record_response(
            self.record_dir.as_deref(),
            "core",
            &self.last_request,
            status.is_success(),
            &bytes,
        );
        Ok((status, bytes))
    }

    /// Convert a successful or error response into `Ok(T)` or an `Err`.
    async fn handle_response<T: serde::de::DeserializeOwned>(
        &self,
        response: reqwest::Response,
    ) -> Result<T> {
        let (status, bytes) = self.read_body(response).await?;

        if status.is_success() {
            return serde_json::from_slice(&bytes).context("failed to deserialise response body");
        }

        Err(self.extract_api_error(status, &bytes))
    }

    /// Convert a successful or error response that carries no JSON body.
    async fn handle_empty_response(&self, response: reqwest::Response) -> Result<()> {
        let (status, bytes) = self.read_body(response).await?;

        if status.is_success() {
            return Ok(());
        }

        Err(self.extract_api_error(status, &bytes))
    }

    /// Convert a `checkavailability` response into a [`ZoneAvailability`].
    ///
    /// The spec marks the 200 body as unstructured. In practice the API returns
    /// `{"Available": <bool>}`, but we tolerate an empty body (a bare 200) by
    /// treating it as "available" so the command still succeeds.
    async fn handle_availability_response(
        &self,
        response: reqwest::Response,
    ) -> Result<ZoneAvailability> {
        let (status, bytes) = self.read_body(response).await?;

        if status.is_success() {
            if bytes.is_empty() {
                return Ok(ZoneAvailability { available: true });
            }
            return serde_json::from_slice(&bytes)
                .context("failed to deserialise availability response body");
        }

        Err(self.extract_api_error(status, &bytes))
    }

    /// Send a request and stream a successful binary body into `writer`
    /// chunk-by-chunk, returning the number of bytes written.
    ///
    /// Used for binary downloads (e.g. invoice PDFs) so an arbitrarily large
    /// payload never has to be buffered in memory. On a non-success status the
    /// (small) error body is buffered so the usual [`ApiError`] can be parsed
    /// and surfaced.
    async fn stream_to_writer<W>(&self, rb: reqwest::RequestBuilder, writer: &mut W) -> Result<u64>
    where
        W: std::io::Write,
    {
        let mut response = self.send(rb).await?;
        let status = response.status();
        if self.debug {
            eprintln!("<< {status}");
        }
        if !status.is_success() {
            // Error bodies are small — buffer to parse the structured error.
            let (status, bytes) = self.read_body(response).await?;
            return Err(self.extract_api_error(status, &bytes));
        }

        let mut total: u64 = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .context("failed to read response chunk")?
        {
            writer
                .write_all(&chunk)
                .context("failed to write downloaded chunk")?;
            total += chunk.len() as u64;
        }
        writer.flush().context("failed to flush writer")?;
        Ok(total)
    }

    /// Try to parse a bunny.net `ApiError` JSON body; fall back to a plain
    /// status-code error when the body is not parseable JSON.
    fn extract_api_error(&self, status: StatusCode, bytes: &bytes::Bytes) -> anyhow::Error {
        if let Ok(mut api_err) = serde_json::from_slice::<ApiError>(bytes) {
            // Fill in status code if the body didn't include it.
            if api_err.status_code == 0 {
                api_err.status_code = status.as_u16();
            }
            anyhow::Error::new(api_err)
        } else {
            let body_text = String::from_utf8_lossy(bytes);
            anyhow::anyhow!("HTTP {status}: {body_text}")
        }
    }
}

/// Render a URL for `--debug` logging with its query string stripped.
///
/// Used exclusively by [`CoreClient::download_billing_record_document`]: the
/// pre-signed billing document URL carries a secret `token` query parameter
/// that must never be printed, even under `--debug`. Keeping the scheme,
/// host, and path intact (while dropping the query string) still tells the
/// caller which host/endpoint was hit, without risking the token.
fn redact_query_string(url: &reqwest::Url) -> String {
    let mut redacted = url.clone();
    let had_query = redacted.query().is_some();
    redacted.set_query(None);
    if had_query {
        format!("{redacted}?<redacted>")
    } else {
        redacted.to_string()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_client_accepts_string_api_key() {
        let client = CoreClient::new("test-key-123");
        assert_eq!(client.api_key, "test-key-123");
        assert_eq!(client.base_url, DEFAULT_BASE_URL);
    }

    #[test]
    fn with_base_url_strips_trailing_slash() {
        let client = CoreClient::with_base_url("key", "https://example.com/");
        assert_eq!(client.base_url, "https://example.com");
    }

    #[test]
    fn auth_sets_access_key_header() {
        let client = CoreClient::new("my-secret");
        // Build a request and verify the header is attached.
        let rb = client.auth(client.http.get("http://localhost"));
        let req = rb.build().unwrap();
        let access_key = req.headers().get("AccessKey").unwrap().to_str().unwrap();
        assert_eq!(access_key, "my-secret");
        let accept = req.headers().get(header::ACCEPT).unwrap().to_str().unwrap();
        assert_eq!(accept, "application/json");
    }
}
