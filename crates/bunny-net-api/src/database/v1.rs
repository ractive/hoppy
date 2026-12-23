//! Types for the parts of the Database API that exist only in v1.
//!
//! bunny.net removed v1 from its published spec on 2026-12-01 without
//! replacing groups, fork, restore and version listing in v3. The endpoints
//! still answer, with no announced end date. They reject scoped API keys.
//! Everything else uses the v3 types in [`super::types`].

use serde::{Deserialize, Serialize};

use super::types::{Authorization, Datapoint};

/// A bunny.net Database (libSQL).
///
/// Returned by v1 endpoints (`GET /v1/databases`, `GET /v1/databases/{db_id}`,
/// `POST /v1/databases`). The `url` field is the libSQL data-plane URL —
/// preserve casing AND trailing slash exactly when passing it to libSQL
/// clients (some reject normalised URLs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Database {
    pub name: String,
    pub id: String,
    pub url: String,
    pub block_reads: bool,
    pub block_writes: bool,
    pub allow_attach: bool,
    pub group_id: String,
    pub group_name: String,
    pub is_schema: bool,
    /// Parent database whose schema this database inherits, if any.
    #[serde(default)]
    pub schema: Option<String>,
    pub version: String,
    pub size_max: String,
    pub current_size: String,
}

/// Wrapper for `POST /v1/databases` response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateDatabaseResponse {
    pub database: Database,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreateDatabasePayload {
    pub slug: String,
    pub group: String,
}

impl CreateDatabasePayload {
    pub fn new(slug: impl Into<String>, group: impl Into<String>) -> Self {
        Self {
            slug: slug.into(),
            group: group.into(),
        }
    }
}

/// Body for `POST /v1/databases/{db_id}/fork`.
///
/// The spec requires `{slug, date}` — a point-in-time fork where `date` is an
/// RFC 3339 / ISO-8601 `date-time` marking the generation to fork from.
///
/// The non-spec `group` field older hoppy releases sent was removed after a
/// live check proved the API ignores it — the fork always lands in the source
/// database's namespace. See `backlog/db-fork-group-field-drift.md`.
#[derive(Debug, Clone, Serialize)]
pub struct ForkDatabasePayload {
    pub slug: String,
    /// Point-in-time to fork from (RFC 3339 `date-time`).
    pub date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkDatabaseResponse {
    pub database: Database,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreVersionDatabasePayload {
    pub generation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreDatabaseResponse {
    /// UUID of the restored generation.
    pub generation: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ListVersionsDatabasePayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub older_than: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer_than: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Generation {
    pub created_at: String,
    pub generation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListVersionsResponse {
    pub generations: Vec<Generation>,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseGroup {
    pub id: String,
    pub name: String,
    pub storage_region: String,
    pub primary_regions: Vec<String>,
    pub replicas_regions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateDatabaseGroupResponse {
    pub group: DatabaseGroup,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadDatabaseGroupResponse {
    pub group: DatabaseGroup,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListDatabaseGroupResponse {
    pub groups: Vec<DatabaseGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeletedGroupResponse {
    pub group: DatabaseGroup,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDatabaseGroupResponse {
    pub group: DatabaseGroup,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreateDatabaseGroupPayload {
    pub display_name: String,
    pub storage_region: String,
    pub primary_regions: Vec<String>,
    pub replicas_regions: Vec<String>,
}

impl CreateDatabaseGroupPayload {
    pub fn new(
        display_name: impl Into<String>,
        storage_region: impl Into<String>,
        primary_regions: Vec<String>,
        replicas_regions: Vec<String>,
    ) -> Self {
        Self {
            display_name: display_name.into(),
            storage_region: storage_region.into(),
            primary_regions,
            replicas_regions,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateDatabaseGroupPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Primary compute region codes (e.g. `DE`, `FR`). Sent only when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_regions: Option<Vec<String>>,
    /// Replica compute region codes (e.g. `UK`, `NY`). Sent only when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replicas_regions: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GenerateTokenDatabaseGroupPayload {
    pub authorization: Authorization,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl GenerateTokenDatabaseGroupPayload {
    pub fn new(authorization: Authorization) -> Self {
        Self {
            authorization,
            expires_at: None,
        }
    }
    pub fn expires_at(mut self, ts: impl Into<String>) -> Self {
        self.expires_at = Some(ts.into());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerateTokenResponse {
    pub token: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleRegionChart {
    pub data: Vec<Datapoint>,
    #[serde(default)]
    pub diff: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatencyChartData {
    pub data: Vec<Datapoint>,
    #[serde(default)]
    pub diff: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatencySingleRegionChart {
    /// Spec exposes `unit` as a string enum (`NoUnit | milliseconds | megabyte`).
    /// Modelled as `String` for forward-compat.
    pub unit: String,
    pub data: std::collections::BTreeMap<String, LatencyChartData>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatsResponse {
    pub row_read_count: SingleRegionChart,
    pub row_write_count: SingleRegionChart,
    pub delegated_write_requests: SingleRegionChart,
    pub storage: SingleRegionChart,
    pub latency: LatencySingleRegionChart,
    pub query_count: SingleRegionChart,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageResponse {
    pub rows_read: u64,
    pub rows_written: u64,
    pub avg_latency_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state")]
pub enum LiveStatus {
    Live {
        metadata: LiveStatusMetadata,
    },
    ReplicaOnly,
    Offline,
    /// Forward-compat: any unknown future state.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveStatusMetadata {
    pub main: String,
    pub replicas: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveMetricsForGroupResponse {
    pub live_metrics: std::collections::BTreeMap<String, LiveStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_deserialises_minimal() {
        let json = r#"{
            "name": "my-app",
            "id": "db_01H0",
            "url": "libsql://group_01-my-app.lite.bunnydb.net/",
            "block_reads": false,
            "block_writes": false,
            "allow_attach": false,
            "group_id": "group_01",
            "group_name": "EU",
            "is_schema": false,
            "version": "0.24.30",
            "size_max": "10737418240",
            "current_size": "16384"
        }"#;
        let db: Database = serde_json::from_str(json).unwrap();
        assert_eq!(db.id, "db_01H0");
        assert!(db.url.ends_with('/'));
        assert!(db.schema.is_none());
    }

    #[test]
    fn live_status_unknown_fallback() {
        let json = r#"{"state":"FuturePending"}"#;
        let status: LiveStatus = serde_json::from_str(json).unwrap();
        assert!(matches!(status, LiveStatus::Unknown));
    }

    #[test]
    fn live_status_live_with_metadata() {
        let json = r#"{"state":"Live","metadata":{"main":"DE","replicas":["FR"]}}"#;
        let status: LiveStatus = serde_json::from_str(json).unwrap();
        match status {
            LiveStatus::Live { metadata } => {
                assert_eq!(metadata.main, "DE");
                assert_eq!(metadata.replicas, vec!["FR".to_owned()]);
            }
            _ => panic!("expected Live"),
        }
    }

    #[test]
    fn create_payload_serialises() {
        let body = CreateDatabasePayload::new("my-app", "group_123");
        let v = serde_json::to_value(&body).unwrap();
        assert_eq!(v["slug"], "my-app");
        assert_eq!(v["group"], "group_123");
    }

    #[test]
    fn update_group_payload_skips_none_fields() {
        let body = UpdateDatabaseGroupPayload {
            display_name: Some("EU".to_owned()),
            ..Default::default()
        };
        let v = serde_json::to_value(&body).unwrap();
        assert_eq!(v["display_name"], "EU");
        assert!(v.get("primary_regions").is_none());
        assert!(v.get("replicas_regions").is_none());
    }

    #[test]
    fn update_group_payload_serialises_regions() {
        let body = UpdateDatabaseGroupPayload {
            display_name: None,
            primary_regions: Some(vec!["DE".to_owned(), "FR".to_owned()]),
            replicas_regions: Some(vec!["UK".to_owned()]),
        };
        let v = serde_json::to_value(&body).unwrap();
        assert!(v.get("display_name").is_none());
        assert_eq!(v["primary_regions"], serde_json::json!(["DE", "FR"]));
        assert_eq!(v["replicas_regions"], serde_json::json!(["UK"]));
    }
}
