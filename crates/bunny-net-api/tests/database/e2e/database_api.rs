use bunny_net_api::database::DatabaseClient;
use bunny_net_api::database::types::{
    Authorization, CreateDatabase, GenerateToken, LiveStatus, UpdateDatabase,
};
use bunny_net_api::database::v1::{
    CreateDatabaseGroupPayload, CreateDatabasePayload, ForkDatabasePayload,
    ListVersionsDatabasePayload,
};
use serde_json::json;
use wiremock::matchers::{body_json, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FIXTURE_DB_GET: &str = include_str!("../../../../../fixtures/database/database_get.json");
const FIXTURE_DB_LIST: &str = include_str!("../../../../../fixtures/database/database_list.json");
const FIXTURE_DB_CREATE: &str =
    include_str!("../../../../../fixtures/database/database_create.json");
const FIXTURE_DB_UPDATE: &str =
    include_str!("../../../../../fixtures/database/database_update.json");
const FIXTURE_DB_DELETE: &str =
    include_str!("../../../../../fixtures/database/database_delete.json");
const FIXTURE_DB_V1: &str = include_str!("../../../../../fixtures/database/database_v1.json");
const FIXTURE_GROUP_GET: &str = include_str!("../../../../../fixtures/database/group_get.json");
const FIXTURE_GROUP_LIST: &str = include_str!("../../../../../fixtures/database/group_list.json");
const FIXTURE_GROUP_CREATE: &str =
    include_str!("../../../../../fixtures/database/group_create.json");
const FIXTURE_TOKEN_MINT: &str = include_str!("../../../../../fixtures/database/token_mint.json");
const FIXTURE_CONFIG: &str = include_str!("../../../../../fixtures/database/config.json");
const FIXTURE_CONFIG_LIMITS: &str =
    include_str!("../../../../../fixtures/database/config_limits.json");
const FIXTURE_ACTIVE_USAGE: &str =
    include_str!("../../../../../fixtures/database/active_usage.json");
const FIXTURE_LIST_VERSIONS: &str =
    include_str!("../../../../../fixtures/database/list_versions.json");
const FIXTURE_USAGE: &str = include_str!("../../../../../fixtures/database/usage.json");
const FIXTURE_STATISTICS: &str = include_str!("../../../../../fixtures/database/statistics.json");
const FIXTURE_LIVE_DB: &str = include_str!("../../../../../fixtures/database/live_db.json");
const FIXTURE_LIVE_GROUP: &str = include_str!("../../../../../fixtures/database/live_group.json");
const FIXTURE_PING_OK: &str = include_str!("../../../../../fixtures/database/ping_ok.json");

const DB_ID: &str = "db_01HX0000000000000000000001";

fn test_client(uri: &str) -> DatabaseClient {
    DatabaseClient::new("db-test-key").with_base_url(uri)
}

fn ok(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json")
}

/// A page with one database, for the pagination test.
fn page(number: i64, more: bool) -> ResponseTemplate {
    let mut body: serde_json::Value = serde_json::from_str(FIXTURE_DB_LIST).unwrap();
    let first = body["Items"][0].clone();
    body["Items"] = json!([first]);
    body["Items"][0]["Id"] = json!(format!("db_{number}"));
    body["CurrentPage"] = json!(number);
    body["HasMoreItems"] = json!(more);
    ResponseTemplate::new(200).set_body_json(body)
}

// ---------------------------------------------------------------------------
// Databases (v3)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_databases_sends_page_and_reads_the_envelope() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/databases"))
        .and(header("AccessKey", "db-test-key"))
        .and(query_param("page", "1"))
        .and(query_param_is_missing("perPage"))
        .and(query_param_is_missing("search"))
        .respond_with(ok(FIXTURE_DB_LIST))
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri())
        .list_databases(1, None, None)
        .await
        .unwrap();
    assert_eq!(resp.items.len(), 3);
    assert_eq!(resp.items[0].id, DB_ID);
    assert_eq!(resp.total_items, 3);
    assert!(!resp.has_more_items);
}

#[tokio::test]
async fn list_all_databases_follows_every_page() {
    let server = MockServer::start().await;
    for (number, more) in [(1, true), (2, false)] {
        Mock::given(method("GET"))
            .and(path("/v3/databases"))
            .and(query_param("page", number.to_string()))
            .and(query_param("perPage", "1000"))
            .and(query_param("search", "app"))
            .respond_with(page(number, more))
            .expect(1)
            .mount(&server)
            .await;
    }
    let dbs = test_client(&server.uri())
        .list_all_databases(Some("app"))
        .await
        .unwrap();
    let ids: Vec<&str> = dbs.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["db_1", "db_2"]);
}

#[tokio::test]
async fn get_database_unwraps_the_envelope() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v3/databases/{DB_ID}")))
        .respond_with(ok(FIXTURE_DB_GET))
        .expect(1)
        .mount(&server)
        .await;
    let db = test_client(&server.uri())
        .get_database(DB_ID)
        .await
        .unwrap();
    assert_eq!(db.name, "my-app");
    assert!(db.url.ends_with('/'));
    assert_eq!(db.current_size_bytes, 16384);
    assert_eq!(db.replicas_regions, ["UK"]);
}

#[tokio::test]
async fn create_database_posts_pascal_case_and_returns_the_id() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/databases"))
        .and(body_json(json!({
            "Name": "my-app",
            "StorageRegion": "eu-west-1",
            "PrimaryRegions": ["DE"],
            "ReplicasRegions": []
        })))
        .respond_with(ok(FIXTURE_DB_CREATE))
        .expect(1)
        .mount(&server)
        .await;
    let id = test_client(&server.uri())
        .create_database(&CreateDatabase::new(
            "my-app",
            "eu-west-1",
            vec!["DE".into()],
            vec![],
        ))
        .await
        .unwrap();
    assert_eq!(id, DB_ID);
}

#[tokio::test]
async fn update_database_sends_only_the_lists_that_are_set() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/v3/databases/db_01"))
        .and(body_json(json!({"ReplicasRegions": ["UK", "NY"]})))
        .respond_with(ok(FIXTURE_DB_UPDATE))
        .expect(1)
        .mount(&server)
        .await;
    let db = test_client(&server.uri())
        .update_database(
            "db_01",
            &UpdateDatabase {
                primary_regions: None,
                replicas_regions: Some(vec!["UK".into(), "NY".into()]),
            },
        )
        .await
        .unwrap();
    assert_eq!(db.replicas_regions, ["UK", "NY"]);
}

#[tokio::test]
async fn delete_database_returns_the_id() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(format!("/v3/databases/{DB_ID}")))
        .respond_with(ok(FIXTURE_DB_DELETE))
        .expect(1)
        .mount(&server)
        .await;
    let id = test_client(&server.uri())
        .delete_database(DB_ID)
        .await
        .unwrap();
    assert_eq!(id, DB_ID);
}

#[tokio::test]
async fn generate_token_uses_put() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/v3/databases/db_01/auth/generate"))
        .and(body_json(json!({"Authorization": "full-access"})))
        .respond_with(ok(FIXTURE_TOKEN_MINT))
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri())
        .generate_database_token("db_01", &GenerateToken::new(Authorization::FullAccess))
        .await
        .unwrap();
    assert!(!resp.token.is_empty());
    assert_eq!(resp.expires_at.as_deref(), Some("2099-01-01T00:00:00Z"));
}

#[tokio::test]
async fn revoke_tokens_accepts_204() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/databases/db_01/auth/revoke"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    test_client(&server.uri())
        .revoke_database_tokens("db_01")
        .await
        .unwrap();
}

#[tokio::test]
async fn statistics_and_usage_send_the_window() {
    let server = MockServer::start().await;
    for (name, body) in [("statistics", FIXTURE_STATISTICS), ("usage", FIXTURE_USAGE)] {
        Mock::given(method("GET"))
            .and(path(format!("/v3/databases/db_01/{name}")))
            .and(query_param("from", "2026-12-01T00:00:00Z"))
            .and(query_param("to", "2026-12-07T00:00:00Z"))
            .respond_with(ok(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    let client = test_client(&server.uri());
    let (from, to) = ("2026-12-01T00:00:00Z", "2026-12-07T00:00:00Z");
    let stats = client
        .get_database_statistics("db_01", from, to)
        .await
        .unwrap();
    assert_eq!(stats.storage.unit, "megabyte");
    assert_eq!(stats.row_read_count.data[1].1, 1.5);
    assert!(stats.latency.data.contains_key("p999"));
    let usage = client.get_database_usage("db_01", from, to).await.unwrap();
    assert_eq!(usage.rows_read, 12345);
}

#[tokio::test]
async fn active_usage_counts_databases() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/databases/active_usage"))
        .respond_with(ok(FIXTURE_ACTIVE_USAGE))
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri()).get_active_usage().await.unwrap();
    assert_eq!((resp.active_db, resp.total_db), (2, 3));
}

#[tokio::test]
async fn live_metrics_posts_the_ids() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/live/live_db"))
        .and(body_json(json!({"DbIds": ["db_a", "db_b"]})))
        .respond_with(ok(FIXTURE_LIVE_DB))
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri())
        .live_metrics(&["db_a".into(), "db_b".into()])
        .await
        .unwrap();
    assert_eq!(resp.live_metrics.len(), 2);
    match &resp.live_metrics[DB_ID] {
        LiveStatus::Live { metadata } => assert_eq!(metadata.main, "DE"),
        other => panic!("expected Live, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Config (v3)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn config_lists_regions_and_limits() {
    let server = MockServer::start().await;
    for (p, body) in [
        ("/v3/config", FIXTURE_CONFIG),
        ("/v3/config/limits", FIXTURE_CONFIG_LIMITS),
    ] {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ok(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    let client = test_client(&server.uri());
    let config = client.get_config().await.unwrap();
    assert_eq!(config.storage_region_available.len(), 2);
    assert_eq!(config.primary_regions[0].id, "DE");
    assert_eq!(
        config.primary_regions[0].country.as_ref().unwrap().alpha2,
        "DE"
    );
    let limits = client.get_config_limits().await.unwrap();
    assert_eq!((limits.current_databases, limits.max_databases), (3, 50));
}

#[tokio::test]
async fn optimal_endpoints_send_the_cdn_server_token() {
    let server = MockServer::start().await;
    let region = json!({"Id": "eu-west-1", "Name": "Europe", "Group": "EU"});
    for (p, body) in [
        (
            "/v3/config/optimal",
            json!({"StorageRegion": region, "PrimaryRegions": [], "ReplicaRegions": []}),
        ),
        (
            "/v3/config/optimal_single",
            json!({"StorageRegion": region, "Region": null}),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(p))
            .and(query_param("cdnServerToken", "tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    let client = test_client(&server.uri());
    let multi = client.get_optimal("tok").await.unwrap();
    assert_eq!(multi.storage_region.id, "eu-west-1");
    let single = client.get_optimal_single("tok").await.unwrap();
    assert!(single.region.is_none());
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

async fn error_for(status: u16, body: serde_json::Value) -> String {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/databases/db_01"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(&server)
        .await;
    let err = test_client(&server.uri())
        .get_database("db_01")
        .await
        .unwrap_err();
    format!("{err:#}")
}

#[tokio::test]
async fn problem_details_become_a_readable_error() {
    let msg = error_for(
        404,
        json!({
            "type": "about:blank", "title": "Not Found", "status": 404,
            "detail": "The database has not been found.", "instance": "/v3/databases/db_01"
        }),
    )
    .await;
    assert_eq!(msg, "HTTP 404 Not Found: The database has not been found.");
}

#[tokio::test]
async fn other_error_bodies_are_shown_as_sent() {
    let msg = error_for(401, json!({"error": "unauthorized"})).await;
    assert_eq!(msg, r#"HTTP 401 Unauthorized: {"error":"unauthorized"}"#);
}

// ---------------------------------------------------------------------------
// v1 only: groups, fork, versions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn create_database_in_group_uses_v1() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/databases"))
        .and(body_json(json!({"slug": "my-app", "group": "group_x"})))
        .respond_with(ok(FIXTURE_DB_V1))
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri())
        .create_database_in_group(&CreateDatabasePayload::new("my-app", "group_x"))
        .await
        .unwrap();
    assert_eq!(resp.database.id, DB_ID);
}

#[tokio::test]
async fn list_versions_posts_filters() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/databases/db_01/list_versions"))
        .and(body_json(serde_json::json!({"limit": 10})))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(FIXTURE_LIST_VERSIONS, "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let body = ListVersionsDatabasePayload {
        limit: Some(10),
        older_than: None,
        newer_than: None,
    };
    let resp = test_client(&server.uri())
        .list_database_versions("db_01", &body)
        .await
        .unwrap();
    assert_eq!(resp.count, 2);
    assert_eq!(resp.generations.len(), 2);
}

#[tokio::test]
async fn fork_database_sends_slug_and_date() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/databases/db_01HX0000000000000000000001/fork"))
        .and(header("AccessKey", "db-test-key"))
        .and(body_json(serde_json::json!({
            "slug": "my-fork",
            "date": "2026-07-10T12:00:00Z",
        })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(FIXTURE_DB_V1, "application/json"))
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri())
        .fork_database(
            "db_01HX0000000000000000000001",
            &ForkDatabasePayload {
                slug: "my-fork".to_owned(),
                date: "2026-07-10T12:00:00Z".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.database.id, "db_01HX0000000000000000000001");
}

#[tokio::test]
async fn list_groups_filters_search() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/groups"))
        .and(query_param("search", "EU"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(FIXTURE_GROUP_LIST, "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri())
        .list_groups(Some("EU"))
        .await
        .unwrap();
    assert_eq!(resp.groups.len(), 2);
}

#[tokio::test]
async fn get_group_returns_envelope() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/groups/group_01"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(FIXTURE_GROUP_GET, "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let resp = test_client(&server.uri())
        .get_group("group_01")
        .await
        .unwrap();
    assert_eq!(resp.group.name, "EU");
    assert_eq!(resp.group.primary_regions, vec!["DE", "FR"]);
}

#[tokio::test]
async fn create_group_posts_payload() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/groups"))
        .and(body_json(serde_json::json!({
            "display_name": "EU",
            "storage_region": "eu-west-1",
            "primary_regions": ["DE"],
            "replicas_regions": []
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(FIXTURE_GROUP_CREATE, "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let body = CreateDatabaseGroupPayload::new("EU", "eu-west-1", vec!["DE".into()], vec![]);
    let resp = test_client(&server.uri())
        .create_group(&body)
        .await
        .unwrap();
    assert_eq!(resp.group.name, "EU");
}

#[tokio::test]
async fn invalidate_group_keys_204() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/groups/group_01/auth/invalidate"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    test_client(&server.uri())
        .invalidate_group_keys("group_01")
        .await
        .unwrap();
}

#[tokio::test]
async fn live_metrics_group_sets_header() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/live/live_group"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(FIXTURE_LIVE_GROUP, "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    test_client(&server.uri())
        .live_metrics_group(&["group_a".into()])
        .await
        .unwrap();
    let received = &server.received_requests().await.unwrap()[0];
    let value = received
        .headers
        .get("group-ids")
        .map(|v| v.to_str().unwrap().to_owned());
    assert_eq!(value, Some("group_a".to_owned()));
}

// ---------------------------------------------------------------------------
// Ping (data plane), pointed at the same wiremock with http://
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ping_returns_ok_on_2xx() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/pipeline"))
        .and(header("Authorization", "Bearer jwt-here"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(FIXTURE_PING_OK, "application/json"))
        .expect(1)
        .mount(&server)
        .await;
    let url = format!("{}/", server.uri());
    let result = test_client(&server.uri()).ping(&url, "jwt-here").await;
    assert!(result.ok, "expected ok=true, got {result:?}");
    assert!(result.error.is_none());
}

#[tokio::test]
async fn ping_returns_error_on_401() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/pipeline"))
        .respond_with(ResponseTemplate::new(401).set_body_string("Unauthorized"))
        .mount(&server)
        .await;
    let url = format!("{}/", server.uri());
    let result = test_client(&server.uri()).ping(&url, "bad-token").await;
    assert!(!result.ok);
    assert!(result.error.unwrap().contains("401"));
}
