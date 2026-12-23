//! Types for the bunny.net Database control-plane API, v3.
//!
//! Captured from `specs/database.json` (API spec version 1.0.3, 2026-12-22).
//! Groups, fork, restore and version listing exist only in v1; their types are
//! in [`super::v1`].
//!
//! Region taxonomy:
//! - `storage_region`: flat storage region (e.g. `eu-west-1`).
//! - `primary_regions` / `replicas_regions`: compute region codes (e.g. `DE`,
//!   `AT`, `AMS`).
//!
//! Regions, region groups and chart units are enums in the spec but `String`
//! here, because bunny adds values silently.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Database
// ---------------------------------------------------------------------------

/// A bunny.net Database (libSQL).
///
/// `url` is the libSQL data-plane URL. Preserve casing AND trailing slash
/// exactly when passing it to libSQL clients (some reject normalised URLs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Database {
    pub id: String,
    pub name: String,
    pub url: String,
    pub block_reads: bool,
    pub block_writes: bool,
    pub size_max_bytes: u64,
    pub current_size_bytes: u64,
    pub storage_region: String,
    pub primary_regions: Vec<String>,
    pub replicas_regions: Vec<String>,
}

/// One page of `GET /v3/databases`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ListDatabasesResponse {
    pub items: Vec<Database>,
    pub current_page: i64,
    pub total_items: i64,
    pub has_more_items: bool,
}

/// `GET` and `PATCH /v3/databases/{db_id}` wrap the database in `Db`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct DatabaseEnvelope {
    pub db: Database,
}

/// `POST /v3/databases` and `DELETE /v3/databases/{db_id}` return only the ID.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct DatabaseIdResponse {
    pub db_id: String,
}

/// Body for `POST /v3/databases`. The API needs at least one primary region.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CreateDatabase {
    /// Lowercase letters, digits and `-`, at most 16 characters.
    pub name: String,
    pub storage_region: String,
    pub primary_regions: Vec<String>,
    pub replicas_regions: Vec<String>,
}

impl CreateDatabase {
    pub fn new(
        name: impl Into<String>,
        storage_region: impl Into<String>,
        primary_regions: Vec<String>,
        replicas_regions: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            storage_region: storage_region.into(),
            primary_regions,
            replicas_regions,
        }
    }
}

/// Body for `PATCH /v3/databases/{db_id}`. A list that is set replaces the
/// whole list; `None` leaves it as it is.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct UpdateDatabase {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_regions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replicas_regions: Option<Vec<String>>,
}

// ---------------------------------------------------------------------------
// Auth tokens
// ---------------------------------------------------------------------------

/// Scope of an auth-token. Spec defines two values; serialised as kebab-case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Authorization {
    FullAccess,
    ReadOnly,
    /// A scope this client does not model yet (forward-compat; the raw string
    /// is not preserved, so never send this back).
    #[serde(other, skip_serializing)]
    Unknown,
}

/// Body for `PUT /v3/databases/{db_id}/auth/generate`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GenerateToken {
    pub authorization: Authorization,
    /// RFC 3339; a token without it lasts until revoked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl GenerateToken {
    pub fn new(authorization: Authorization) -> Self {
        Self {
            authorization,
            expires_at: None,
        }
    }

    #[must_use]
    pub fn expires_at(mut self, ts: impl Into<String>) -> Self {
        self.expires_at = Some(ts.into());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GeneratedToken {
    pub token: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

// ---------------------------------------------------------------------------
// Statistics / usage / active
// ---------------------------------------------------------------------------

/// `[timestamp, value]` data point. The spec types it as a heterogeneous tuple.
pub type Datapoint = (String, f64);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Chart {
    pub unit: String,
    pub data: Vec<Datapoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LatencySeries {
    pub data: Vec<Datapoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LatencyChart {
    pub unit: String,
    /// By percentile: `average`, `p50`, …, `p999`.
    pub data: BTreeMap<String, LatencySeries>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DatabaseStatistics {
    pub row_read_count: Chart,
    pub row_write_count: Chart,
    pub delegated_write_requests: Chart,
    pub storage: Chart,
    pub latency: LatencyChart,
    pub query_count: Chart,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DatabaseUsage {
    pub rows_read: u64,
    pub rows_written: u64,
    pub avg_latency_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ActiveUsage {
    pub active_db: u64,
    pub total_db: i64,
    pub total_db_size: String,
}

// ---------------------------------------------------------------------------
// Live metrics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "State")]
pub enum LiveStatus {
    Live {
        #[serde(rename = "Metadata")]
        metadata: LiveStatusMetadata,
    },
    ReplicaOnly,
    Offline,
    /// Forward-compat: any unknown future state.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LiveStatusMetadata {
    pub main: String,
    pub replicas: Vec<String>,
}

/// By database ID. IDs the key may not see are left out by the API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LiveMetrics {
    pub live_metrics: BTreeMap<String, LiveStatus>,
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StorageRegion {
    pub id: String,
    pub name: String,
    /// Region group (e.g. `EU`, `NA`).
    pub group: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Country {
    /// ISO 3166-1 alpha-2 code.
    pub alpha2: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Region {
    pub id: String,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub group: String,
    #[serde(default)]
    pub country: Option<Country>,
}

/// The regions available to the account.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Config {
    pub storage_region_available: Vec<StorageRegion>,
    pub primary_regions: Vec<Region>,
    pub replica_regions: Vec<Region>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Limits {
    pub current_databases: u32,
    pub max_databases: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OptimalConfig {
    pub storage_region: StorageRegion,
    pub primary_regions: Vec<Region>,
    pub replica_regions: Vec<Region>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OptimalSingleConfig {
    pub storage_region: StorageRegion,
    /// `None` when no region is available.
    #[serde(default)]
    pub region: Option<Region>,
}

// ---------------------------------------------------------------------------
// Error
// ---------------------------------------------------------------------------

/// The parts of a v3 problem details body (RFC 9457) worth showing.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct Problem {
    pub title: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// Structured detail: a string, or an object with the reasons nested in it.
    #[serde(default)]
    pub details: Option<serde_json::Value>,
}

impl Problem {
    /// `detail`, then the reasons found in `details`.
    pub fn message(&self) -> String {
        let mut parts = vec![self.detail.clone().unwrap_or_else(|| self.title.clone())];
        if let Some(details) = &self.details {
            let mut reasons = Vec::new();
            collect_reasons(details, &mut reasons);
            if reasons.is_empty() && !details.is_null() {
                reasons.push(details.to_string());
            }
            parts.extend(reasons);
        }
        parts.join(": ")
    }
}

/// bunny puts the reason in a bare string, in `Err`, or in the `Error` of each
/// `SchemaValidation` entry.
fn collect_reasons(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_reasons(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for key in ["Err", "Error", "SchemaValidation"] {
                if let Some(v) = map.get(key) {
                    collect_reasons(v, out);
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Hoppy-only: ping result for `db ping`
// ---------------------------------------------------------------------------

/// Result of a libSQL `SELECT 1` against the data-plane endpoint.
///
/// Returned as a typed value (rather than a free-form message) so it's easy
/// to consume in CI gates (the field-report's primary use case).
#[derive(Debug, Clone, Serialize)]
pub struct PingResult {
    pub ok: bool,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(json: serde_json::Value) -> String {
        serde_json::from_value::<Problem>(json).unwrap().message()
    }

    #[test]
    fn problem_messages_include_the_reason() {
        // All four seen live on 2026-12-23.
        assert_eq!(
            problem(serde_json::json!({
                "type": "about:blank", "title": "Not Found", "status": 404,
                "detail": "The database has not been found."
            })),
            "The database has not been found."
        );
        assert_eq!(
            problem(serde_json::json!({
                "title": "Bad Request", "detail": "Issue with query string",
                "details": "missing field `page`"
            })),
            "Issue with query string: missing field `page`"
        );
        assert_eq!(
            problem(serde_json::json!({
                "title": "Bad Request", "detail": "invalid request",
                "details": {"Err": "Name: `a_b` is not a slug"}
            })),
            "invalid request: Name: `a_b` is not a slug"
        );
        assert_eq!(
            problem(serde_json::json!({
                "title": "Bad Request", "detail": "invalid request",
                "details": {"SchemaValidation": [{
                    "InstanceLocation": "/PrimaryRegions/0",
                    "Error": "\"de\" is not one of [\"DE\"]"
                }]}
            })),
            "invalid request: \"de\" is not one of [\"DE\"]"
        );
    }

    #[test]
    fn problem_messages_never_drop_unknown_details() {
        assert_eq!(
            problem(serde_json::json!({"title": "Conflict", "details": {"Max": 1}})),
            r#"Conflict: {"Max":1}"#
        );
        assert_eq!(
            problem(serde_json::json!({"title": "Conflict", "detail": null, "details": null})),
            "Conflict"
        );
    }

    #[test]
    fn unknown_authorization_deserialises_but_refuses_to_serialise() {
        assert_eq!(
            serde_json::from_str::<Authorization>("\"superuser\"").unwrap(),
            Authorization::Unknown
        );
        assert!(serde_json::to_string(&Authorization::Unknown).is_err());
    }

    #[test]
    fn token_body_has_pascal_keys_and_kebab_scope() {
        let body = GenerateToken::new(Authorization::ReadOnly);
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({"Authorization": "read-only"})
        );
        let body = GenerateToken::new(Authorization::FullAccess).expires_at("2027-01-01T00:00:00Z");
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({
                "Authorization": "full-access", "ExpiresAt": "2027-01-01T00:00:00Z"
            })
        );
    }

    #[test]
    fn live_status_round_trips() {
        let live = serde_json::json!({
            "State": "Live", "Metadata": {"Main": "DE", "Replicas": ["FR"]}
        });
        let status: LiveStatus = serde_json::from_value(live.clone()).unwrap();
        assert_eq!(serde_json::to_value(&status).unwrap(), live);

        let status: LiveStatus = serde_json::from_str(r#"{"State":"FuturePending"}"#).unwrap();
        assert!(matches!(status, LiveStatus::Unknown));
    }

    #[test]
    fn country_code_key_matches_the_api() {
        let country: Country = serde_json::from_str(r#"{"Alpha2":"DE"}"#).unwrap();
        assert_eq!(country.alpha2, "DE");
    }

    #[test]
    fn update_body_skips_lists_that_are_not_set() {
        let v = serde_json::to_value(UpdateDatabase::default()).unwrap();
        assert_eq!(v, serde_json::json!({}));
        let v = serde_json::to_value(UpdateDatabase {
            primary_regions: None,
            replicas_regions: Some(vec![]),
        })
        .unwrap();
        assert_eq!(v, serde_json::json!({"ReplicasRegions": []}));
    }
}
