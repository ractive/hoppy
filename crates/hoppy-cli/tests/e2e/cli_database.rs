use super::support;

use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DB_ID: &str = "db_01HX0000000000000000000001";

fn hoppy_db_cmd(api_key: &str, db_url: &str) -> assert_cmd::Command {
    let mut cmd = support::hoppy_cmd();
    cmd.env("BUNNY_API_KEY", api_key);
    cmd.env("BUNNY_DATABASE_URL", db_url);
    cmd
}

fn fixture_response(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(
        support::fixture(&format!("database/{name}")),
        "application/json",
    )
}

/// Answer `verb p` with a fixture. The request must come exactly once.
async fn mock(server: &MockServer, verb: &str, p: &str, fixture: &str) {
    Mock::given(method(verb))
        .and(path(p))
        .and(header("AccessKey", "test-api-key"))
        .respond_with(fixture_response(fixture))
        .expect(1)
        .mount(server)
        .await;
}

/// Same, and the request body must be exactly `body`.
async fn mock_body(server: &MockServer, verb: &str, p: &str, body: Value, fixture: &str) {
    Mock::given(method(verb))
        .and(path(p))
        .and(body_json(body))
        .respond_with(fixture_response(fixture))
        .expect(1)
        .mount(server)
        .await;
}

struct Run {
    ok: bool,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        assert!(self.ok, "stderr: {}", self.stderr);
        serde_json::from_str(&self.stdout).expect("stdout is JSON")
    }
}

/// Run `hoppy --yes --format <format> db <args>`.
fn db(uri: &str, format: &str, args: &[&str]) -> Run {
    let output = hoppy_db_cmd("test-api-key", uri)
        .args(["--yes", "--format", format, "db"])
        .args(args)
        .output()
        .unwrap();
    Run {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// No server listens here: for calls that must fail before any request.
const NOWHERE: &str = "http://127.0.0.1:1";

fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&support::fixture(&format!("database/{name}"))).unwrap()
}

// ---------------------------------------------------------------------------
// Databases
// ---------------------------------------------------------------------------

#[tokio::test]
async fn db_list_json() {
    let server = MockServer::start().await;
    mock(&server, "GET", "/v3/databases", "database_list.json").await;
    let run = db(&server.uri(), "json", &["list"]);
    assert!(run.ok, "stderr: {}", run.stderr);
    insta::assert_snapshot!(run.stdout);
}

#[tokio::test]
async fn db_list_forwards_paging_and_search() {
    let server = MockServer::start().await;
    let mut body = fixture_json("database_list.json");
    body["CurrentPage"] = json!(2);
    body["TotalItems"] = json!(99);
    body["HasMoreItems"] = json!(true);
    Mock::given(method("GET"))
        .and(path("/v3/databases"))
        .and(query_param("page", "2"))
        .and(query_param("perPage", "3"))
        .and(query_param("search", "app"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(2)
        .mount(&server)
        .await;
    let run = db(
        &server.uri(),
        "table",
        &["list", "--page", "2", "--per-page", "3", "--search", "app"],
    );
    assert!(run.ok, "stderr: {}", run.stderr);
    for needle in [
        "my-app-staging",
        "eu-west-1",
        "NY,LA",
        "12.00 MB",
        "libsql://",
    ] {
        assert!(
            run.stdout.contains(needle),
            "missing {needle}: {}",
            run.stdout
        );
    }
    assert!(
        run.stderr.contains("99 databases in total") && run.stderr.contains("--all"),
        "stderr: {}",
        run.stderr
    );

    let quiet = db(
        &server.uri(),
        "table",
        &[
            "list",
            "--page",
            "2",
            "--per-page",
            "3",
            "--search",
            "app",
            "--quiet",
        ],
    );
    assert!(quiet.ok && quiet.stdout.contains("my-app-staging"));
    assert!(quiet.stderr.is_empty(), "stderr: {}", quiet.stderr);
}

#[tokio::test]
async fn db_list_all_joins_the_pages() {
    let server = MockServer::start().await;
    for (page, more) in [(1, true), (2, false)] {
        let mut body = fixture_json("database_list.json");
        body["HasMoreItems"] = json!(more);
        Mock::given(method("GET"))
            .and(path("/v3/databases"))
            .and(query_param("page", page.to_string()))
            .and(query_param("perPage", "1000"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    let json = db(&server.uri(), "json", &["list", "--all"]).json();
    assert_eq!(json["Items"].as_array().unwrap().len(), 6);
    assert_eq!(json["TotalItems"], 6);
    assert_eq!(json["HasMoreItems"], false);
}

#[tokio::test]
async fn db_list_table_empty() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/databases"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Items": [], "CurrentPage": 1, "TotalItems": 0, "HasMoreItems": false
        })))
        .mount(&server)
        .await;
    let run = db(&server.uri(), "table", &["list"]);
    assert!(run.ok);
    assert!(run.stderr.contains("No results."), "stderr: {}", run.stderr);
}

#[tokio::test]
async fn db_list_rejects_page_values_the_api_does_not_take() {
    for args in [
        ["list", "--page", "0"],
        ["list", "--per-page", "0"],
        ["list", "--per-page", "1001"],
    ] {
        let run = db(NOWHERE, "json", &args);
        assert!(!run.ok);
        assert!(run.stderr.contains("invalid value"), "{}", run.stderr);
    }
}

#[tokio::test]
async fn db_get_json() {
    let server = MockServer::start().await;
    let p = format!("/v3/databases/{DB_ID}");
    mock(&server, "GET", &p, "database_get.json").await;
    let run = db(&server.uri(), "json", &["get", "--id", DB_ID]);
    assert!(run.ok, "stderr: {}", run.stderr);
    insta::assert_snapshot!(run.stdout);
}

#[tokio::test]
async fn db_get_table_and_text() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v3/databases/{DB_ID}")))
        .respond_with(fixture_response("database_get.json"))
        .expect(2)
        .mount(&server)
        .await;
    let table = db(&server.uri(), "table", &["get", DB_ID]);
    assert!(table.ok);
    assert!(table.stdout.contains("PrimaryRegions"), "{}", table.stdout);
    let text = db(&server.uri(), "text", &["get", DB_ID]);
    assert!(text.stdout.contains("Name\tmy-app"), "{}", text.stdout);
}

#[tokio::test]
async fn db_create_posts_regions_and_shows_the_database() {
    let server = MockServer::start().await;
    mock_body(
        &server,
        "POST",
        "/v3/databases",
        json!({
            "Name": "my-app",
            "StorageRegion": "eu-west-1",
            "PrimaryRegions": ["DE", "FR"],
            "ReplicasRegions": ["UK"]
        }),
        "database_create.json",
    )
    .await;
    let p = format!("/v3/databases/{DB_ID}");
    mock(&server, "GET", &p, "database_get.json").await;

    let json = db(
        &server.uri(),
        "json",
        &[
            "create",
            "--name",
            "my-app",
            "--storage-region",
            "eu-west-1",
            "--primary-region",
            "DE",
            "--primary-region",
            "FR",
            "--replicas-region",
            "UK",
        ],
    )
    .json();
    assert_eq!(json["Id"], DB_ID);
    assert!(json["Url"].as_str().unwrap().starts_with("libsql://"));
}

/// The spelling of hoppy 0.10 and older.
#[tokio::test]
async fn db_create_with_slug_and_group_still_works() {
    let server = MockServer::start().await;
    mock_body(
        &server,
        "POST",
        "/v1/databases",
        json!({"slug": "my-app", "group": "group_01"}),
        "database_v1.json",
    )
    .await;
    let p = format!("/v3/databases/{DB_ID}");
    mock(&server, "GET", &p, "database_get.json").await;
    let json = db(
        &server.uri(),
        "json",
        &["create", "--slug", "my-app", "--group", "group_01"],
    )
    .json();
    assert_eq!(json["Id"], DB_ID);
}

/// A scoped key may create but not read. The database exists, so this must
/// not look like a failure.
#[tokio::test]
async fn db_create_succeeds_when_the_database_cannot_be_read_back() {
    let server = MockServer::start().await;
    mock(&server, "POST", "/v3/databases", "database_create.json").await;
    Mock::given(method("GET"))
        .and(path(format!("/v3/databases/{DB_ID}")))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "title": "Forbidden", "detail": "You are not allowed to perform this action"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let run = db(
        &server.uri(),
        "json",
        &[
            "create",
            "--name",
            "my-app",
            "--storage-region",
            "eu-west-1",
            "--primary-region",
            "DE",
        ],
    );
    assert!(
        run.stderr.contains("could not read it back"),
        "{}",
        run.stderr
    );
    assert_eq!(run.json()["Id"], DB_ID);
}

#[tokio::test]
async fn db_create_validates_arguments_locally() {
    let regions = ["--storage-region", "eu-west-1", "--primary-region", "DE"];
    for (name, reason) in [
        ("wardrobe-assistants-admin", "name too long"),
        ("MyApp", "lowercase"),
        ("my_app", "lowercase"),
    ] {
        let mut args = vec!["create", "--name", name];
        args.extend(regions);
        let run = db(NOWHERE, "json", &args);
        assert!(!run.ok);
        assert!(run.stderr.contains(reason), "{name}: {}", run.stderr);
    }

    let run = db(NOWHERE, "json", &["create", "--name", "my-app"]);
    assert!(!run.ok);
    assert!(
        run.stderr.contains("--storage-region") && run.stderr.contains("--primary-region"),
        "{}",
        run.stderr
    );

    let mut args = vec!["create", "--name", "my-app", "--group", "group_01"];
    args.extend(regions);
    let run = db(NOWHERE, "json", &args);
    assert!(!run.ok);
    assert!(run.stderr.contains("cannot be used with"), "{}", run.stderr);
}

#[tokio::test]
async fn db_update_replaces_only_the_lists_given() {
    let server = MockServer::start().await;
    mock_body(
        &server,
        "PATCH",
        "/v3/databases/db_01",
        json!({"ReplicasRegions": ["UK", "NY"]}),
        "database_update.json",
    )
    .await;
    let json = db(
        &server.uri(),
        "json",
        &[
            "update",
            "db_01",
            "--replicas-region",
            "UK",
            "--replicas-region",
            "NY",
        ],
    )
    .json();
    assert_eq!(json["ReplicasRegions"], json!(["UK", "NY"]));
}

#[tokio::test]
async fn db_update_requires_a_flag() {
    let run = db(NOWHERE, "json", &["update", "db_01"]);
    assert!(!run.ok);
    assert!(
        run.stderr.contains("at least one update flag"),
        "{}",
        run.stderr
    );
}

#[tokio::test]
async fn db_delete_reports_the_id() {
    let server = MockServer::start().await;
    let p = format!("/v3/databases/{DB_ID}");
    mock(&server, "DELETE", &p, "database_delete.json").await;
    let json = db(&server.uri(), "json", &["delete", DB_ID]).json();
    assert_eq!(json["Id"], DB_ID);
}

#[tokio::test]
async fn db_errors_show_what_bunny_says() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/databases/db_01"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "type": "about:blank", "title": "Not Found", "status": 404,
            "detail": "The database has not been found.", "instance": "/v3/databases/db_01"
        })))
        .mount(&server)
        .await;
    let run = db(&server.uri(), "table", &["get", "db_01"]);
    assert!(!run.ok);
    assert!(
        run.stderr
            .contains("HTTP 404 Not Found: The database has not been found."),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("about:blank"), "{}", run.stderr);
}

// ---------------------------------------------------------------------------
// Tokens and ping
// ---------------------------------------------------------------------------

#[tokio::test]
async fn db_token_mint_redacts_jwt_by_default() {
    let server = MockServer::start().await;
    mock_body(
        &server,
        "PUT",
        "/v3/databases/db_01/auth/generate",
        json!({"Authorization": "read-only", "ExpiresAt": "2027-01-01T00:00:00Z"}),
        "token_mint.json",
    )
    .await;
    let run = db(
        &server.uri(),
        "json",
        &[
            "token",
            "mint",
            "--db-id",
            "db_01",
            "--authorization",
            "read-only",
            "--expires-at",
            "2027-01-01T00:00:00Z",
        ],
    );
    assert!(run.ok, "stderr: {}", run.stderr);
    assert!(
        !run.stdout.contains("eyJhbGc"),
        "raw JWT leaked: {}",
        run.stdout
    );
    assert!(run.stdout.contains("<set, length="), "{}", run.stdout);
    assert!(run.stdout.contains("read-only"));
}

#[tokio::test]
async fn db_token_mint_debug_hides_the_jwt() {
    let server = MockServer::start().await;
    mock(
        &server,
        "PUT",
        "/v3/databases/db_01/auth/generate",
        "token_mint.json",
    )
    .await;
    let run = db(
        &server.uri(),
        "json",
        &["token", "mint", "--db-id", "db_01", "--debug"],
    );
    assert!(run.ok, "stderr: {}", run.stderr);
    assert!(run.stderr.contains("auth/generate"), "{}", run.stderr);
    assert!(!run.stderr.contains("eyJhbGc"), "{}", run.stderr);
}

#[tokio::test]
async fn db_token_mint_reveal_shows_jwt() {
    let server = MockServer::start().await;
    mock(
        &server,
        "PUT",
        "/v3/databases/db_01/auth/generate",
        "token_mint.json",
    )
    .await;
    let run = db(
        &server.uri(),
        "json",
        &["token", "mint", "--db-id", "db_01", "--reveal"],
    );
    assert!(run.ok, "stderr: {}", run.stderr);
    assert!(run.stdout.contains("eyJhbGc"), "{}", run.stdout);
}

#[tokio::test]
async fn db_token_invalidate_revokes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/databases/db_01/auth/revoke"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let json = db(
        &server.uri(),
        "json",
        &["token", "invalidate", "--db-id", "db_01"],
    )
    .json();
    assert_eq!(json["DbId"], "db_01");
}

#[tokio::test]
async fn db_ping_uses_database_url_and_mints_token() {
    let ping_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/pipeline"))
        .respond_with(fixture_response("ping_ok.json"))
        .expect(1)
        .mount(&ping_server)
        .await;

    let server = MockServer::start().await;
    let mut body = fixture_json("database_get.json");
    body["Db"]["Url"] = json!(format!("{}/", ping_server.uri()));
    Mock::given(method("GET"))
        .and(path("/v3/databases/db_01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(&server)
        .await;
    mock_body(
        &server,
        "PUT",
        "/v3/databases/db_01/auth/generate",
        json!({"Authorization": "read-only"}),
        "token_mint.json",
    )
    .await;

    let json = db(&server.uri(), "json", &["ping", "--id", "db_01"]).json();
    assert_eq!(json["ok"], true);
}

// ---------------------------------------------------------------------------
// Statistics, usage, live
// ---------------------------------------------------------------------------

#[tokio::test]
async fn db_statistics_and_usage_keep_the_api_keys() {
    let server = MockServer::start().await;
    for name in ["statistics", "usage"] {
        Mock::given(method("GET"))
            .and(path(format!("/v3/databases/db_01/{name}")))
            .and(query_param("from", "2026-12-22T00:00:00Z"))
            .respond_with(fixture_response(&format!("{name}.json")))
            .expect(1)
            .mount(&server)
            .await;
    }
    let window = ["--from", "2026-12-22", "--to", "2026-12-23"];
    let mut args = vec!["statistics", "db_01"];
    args.extend(window);
    let stats = db(&server.uri(), "json", &args).json();
    assert_eq!(stats, fixture_json("statistics.json"));
    args[0] = "usage";
    let usage = db(&server.uri(), "json", &args).json();
    assert_eq!(usage["RowsRead"], 12345);
}

#[tokio::test]
async fn db_active_usage_in_every_format() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/databases/active_usage"))
        .respond_with(fixture_response("active_usage.json"))
        .expect(3)
        .mount(&server)
        .await;
    let json = db(&server.uri(), "json", &["active-usage"]).json();
    assert_eq!(json, fixture_json("active_usage.json"));
    let table = db(&server.uri(), "table", &["active-usage"]);
    assert!(!table.stdout.trim_start().starts_with('{'));
    assert!(table.stdout.contains("ActiveDb"), "{}", table.stdout);
    let text = db(&server.uri(), "text", &["active-usage"]);
    assert!(text.stdout.contains("TotalDb\t3"), "{}", text.stdout);
}

#[tokio::test]
async fn db_live_keeps_the_database_ids() {
    let server = MockServer::start().await;
    mock_body(
        &server,
        "POST",
        "/v3/live/live_db",
        json!({"DbIds": [DB_ID, "db_01HX0000000000000000000002"]}),
        "live_db.json",
    )
    .await;
    let json = db(
        &server.uri(),
        "json",
        &[
            "live",
            "--id",
            DB_ID,
            "--id",
            "db_01HX0000000000000000000002",
        ],
    )
    .json();
    assert_eq!(json["LiveMetrics"][DB_ID]["State"], "Live");
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

#[tokio::test]
async fn db_config_show_in_every_format() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/config"))
        .respond_with(fixture_response("config.json"))
        .expect(3)
        .mount(&server)
        .await;
    let json = db(&server.uri(), "json", &["config", "show"]).json();
    assert_eq!(json, fixture_json("config.json"));

    let table = db(&server.uri(), "table", &["config", "show"]);
    for needle in ["eu-west-1", "Frankfurt", "London"] {
        assert!(table.stdout.contains(needle), "{needle}: {}", table.stdout);
    }
    for needle in ["Storage regions", "Primary regions", "Replica regions"] {
        assert!(table.stderr.contains(needle), "{needle}: {}", table.stderr);
    }

    let text = db(&server.uri(), "text", &["config", "show"]);
    for needle in [
        "storage\teu-west-1",
        "primary\tDE\tFrankfurt",
        "replica\tUK\tLondon",
    ] {
        assert!(text.stdout.contains(needle), "{needle}: {}", text.stdout);
    }
}

#[tokio::test]
async fn db_config_limits_in_every_format() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/config/limits"))
        .respond_with(fixture_response("config_limits.json"))
        .expect(3)
        .mount(&server)
        .await;
    let json = db(&server.uri(), "json", &["config", "limits"]).json();
    assert_eq!(json, fixture_json("config_limits.json"));
    let table = db(&server.uri(), "table", &["config", "limits"]);
    assert!(table.stdout.contains("Max Databases"), "{}", table.stdout);
    let text = db(&server.uri(), "text", &["config", "limits"]);
    assert!(text.stdout.contains("MaxDatabases\t50"), "{}", text.stdout);
}

#[tokio::test]
async fn db_config_optimal_sends_the_cdn_server_token() {
    let server = MockServer::start().await;
    let region = json!({"Id": "eu-west-1", "Name": "Europe", "Group": "EU"});
    for (name, body) in [
        (
            "optimal",
            json!({"StorageRegion": region, "PrimaryRegions": [], "ReplicaRegions": []}),
        ),
        (
            "optimal_single",
            json!({"StorageRegion": region, "Region": null}),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/v3/config/{name}")))
            .and(query_param("cdnServerToken", "tok-abc"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    for cmd in ["optimal", "optimal-single"] {
        let args = ["config", cmd, "--cdn-server-token", "tok-abc"];
        let json = db(&server.uri(), "json", &args).json();
        assert_eq!(json["StorageRegion"]["Id"], "eu-west-1", "{cmd}");
    }
}

// ---------------------------------------------------------------------------
// v1 only: groups, fork, versions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn db_group_generate_keys_redacts_jwt() {
    let server = MockServer::start().await;
    mock_body(
        &server,
        "POST",
        "/v1/groups/group_01/auth/generate",
        json!({"authorization": "full-access"}),
        "group_token.json",
    )
    .await;
    let run = db(
        &server.uri(),
        "json",
        &["group", "generate-keys", "group_01"],
    );
    assert!(run.ok, "stderr: {}", run.stderr);
    assert!(!run.stdout.contains("eyJhbGc"), "{}", run.stdout);
}

#[tokio::test]
async fn db_group_live_keeps_the_group_ids() {
    let server = MockServer::start().await;
    mock(&server, "POST", "/v1/live/live_group", "live_group.json").await;
    let id = "group_01HX0000000000000000000001";
    let json = db(&server.uri(), "json", &["group", "live", "--id", id]).json();
    assert_eq!(json["LiveMetrics"][id]["Metadata"]["Main"], "DE");
}

#[tokio::test]
async fn db_fork_sends_slug_and_date_and_shows_the_fork() {
    let server = MockServer::start().await;
    mock_body(
        &server,
        "POST",
        "/v1/databases/db_src/fork",
        json!({"slug": "my-fork", "date": "2026-07-10T12:00:00Z"}),
        "database_v1.json",
    )
    .await;
    let p = format!("/v3/databases/{DB_ID}");
    mock(&server, "GET", &p, "database_get.json").await;
    let json = db(
        &server.uri(),
        "json",
        &[
            "fork",
            "db_src",
            "--target",
            "my-fork",
            "--date",
            "2026-07-10T12:00:00Z",
        ],
    )
    .json();
    assert_eq!(json["Id"], DB_ID);
}

#[tokio::test]
async fn db_fork_rejects_group() {
    // iter-81: --group was removed after a live check proved the API ignores
    // it (forks always land in the source namespace). Must be a clap usage
    // error (no HTTP call).
    let output = hoppy_db_cmd("test-api-key", "http://127.0.0.1:1")
        .args([
            "db",
            "fork",
            "--id",
            "db_01",
            "--target",
            "my-fork",
            "--date",
            "2026-07-10T12:00:00Z",
            "--group",
            "group_01",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--group"), "got: {stderr}");
}

#[tokio::test]
async fn db_fork_requires_date() {
    // Missing --date must be a clap usage error (exit 2), no HTTP call.
    let output = hoppy_db_cmd("test-api-key", "http://127.0.0.1:1")
        .args(["db", "fork", "--id", "db_01", "--target", "my-fork"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--date"), "got: {stderr}");
}

#[tokio::test]
async fn db_versions_forwards_older_and_newer_than() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/databases/db_01/list_versions"))
        .and(header("AccessKey", "test-api-key"))
        .and(body_json(json!({
            "limit": 5,
            "older_than": "2026-05-10T00:00:00Z",
            "newer_than": "2026-05-01T00:00:00Z"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("database/list_versions.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args([
            "--format",
            "json",
            "db",
            "versions",
            "--id",
            "db_01",
            "--limit",
            "5",
            "--older-than",
            "2026-05-10T00:00:00Z",
            "--newer-than",
            "2026-05-01T00:00:00Z",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "db versions failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn db_group_list_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/groups"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("database/group_list.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "db", "group", "list"])
        .output()
        .unwrap();
    assert!(output.status.success());
    insta::assert_snapshot!(String::from_utf8_lossy(&output.stdout));
}

#[tokio::test]
async fn db_group_create_valid_regions_proceeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/config"))
        .and(header("AccessKey", "test-api-key"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(support::fixture("database/config.json"), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/groups"))
        .and(header("AccessKey", "test-api-key"))
        .and(body_json(json!({
            "display_name": "EU",
            "storage_region": "eu-west-1",
            "primary_regions": ["DE"],
            "replicas_regions": ["UK"]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("database/group_create.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args([
            "--format",
            "json",
            "db",
            "group",
            "create",
            "--display-name",
            "EU",
            "--storage-region",
            "eu-west-1",
            "--primary-region",
            "DE",
            "--replicas-region",
            "UK",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn db_group_create_unknown_region_fails_before_post() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/config"))
        .and(header("AccessKey", "test-api-key"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(support::fixture("database/config.json"), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    // The pre-flight check must fail before any mutating request: a POST
    // to /v1/groups is explicitly forbidden via expect(0).
    Mock::given(method("POST"))
        .and(path("/v1/groups"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args([
            "db",
            "group",
            "create",
            "--display-name",
            "EU",
            "--storage-region",
            "atlantis-1",
            "--primary-region",
            "DE",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("atlantis-1") && stderr.contains("not a known region"),
        "stderr: {stderr}"
    );
    assert!(
        stderr.contains("eu-west-1"),
        "expected the valid-values list in the error, got: {stderr}"
    );
}

#[tokio::test]
async fn db_group_create_casing_mismatch_shows_did_you_mean() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/config"))
        .and(header("AccessKey", "test-api-key"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(support::fixture("database/config.json"), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    // Casing-only mismatch must also fail before any mutating request.
    Mock::given(method("POST"))
        .and(path("/v1/groups"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args([
            "db",
            "group",
            "create",
            "--display-name",
            "EU",
            "--storage-region",
            "eu-west-1",
            "--primary-region",
            "de", // lowercase — valid id is "DE"
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("did you mean 'DE'"), "stderr: {stderr}");
}

#[tokio::test]
async fn db_group_update_display_name() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/v1/groups/group_01"))
        .and(header("AccessKey", "test-api-key"))
        .and(body_json(json!({ "display_name": "EU-renamed" })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("database/group_update.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args([
            "--format",
            "json",
            "db",
            "group",
            "update",
            "--id",
            "group_01",
            "--display-name",
            "EU-renamed",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "group update failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn db_group_update_regions() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/v1/groups/group_01"))
        .and(header("AccessKey", "test-api-key"))
        .and(body_json(json!({
            "primary_regions": ["DE", "FR"],
            "replicas_regions": ["UK", "NY"]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("database/group_update.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args([
            "--format",
            "json",
            "db",
            "group",
            "update",
            "--id",
            "group_01",
            "--primary-region",
            "DE",
            "--primary-region",
            "FR",
            "--replicas-region",
            "UK",
            "--replicas-region",
            "NY",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "group update regions failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn db_group_update_requires_a_flag() {
    let server = MockServer::start().await;
    let output = hoppy_db_cmd("test-api-key", &server.uri())
        .args(["db", "group", "update", "--id", "group_01"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("at least one update flag"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

// ---------------------------------------------------------------------------
// Live
// ---------------------------------------------------------------------------

/// Creates one database on the real account and removes it again.
#[cfg(feature = "live-api")]
#[test]
fn live_db_lifecycle() {
    support::run_lifecycle(|cleanup| {
        // Names are limited to 16 characters, too short for `unique_name`.
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let name = format!("hoppytest-{:06}", secs % 1_000_000);

        let create = support::hoppy_live_json(&[
            "db",
            "create",
            "--name",
            &name,
            "--storage-region",
            "eu-west-1",
            "--primary-region",
            "DE",
        ]);
        assert!(create.success, "create failed: {}", create.stderr);
        let id = create.json.as_ref().unwrap()["Id"]
            .as_str()
            .unwrap()
            .to_owned();
        cleanup.push(&["db", "delete", &id]);

        let list = support::hoppy_live_json(&["db", "list", "--search", &name]);
        assert!(list.success, "list failed: {}", list.stderr);
        assert_eq!(list.json.as_ref().unwrap()["Items"][0]["Id"], id.as_str());

        let update = support::hoppy_live_json(&["db", "update", &id, "--replicas-region", "UK"]);
        assert!(update.success, "update failed: {}", update.stderr);
        assert_eq!(
            update.json.as_ref().unwrap()["ReplicasRegions"],
            json!(["UK"])
        );

        // bunny answers 423 "temporarily locked" for a moment after a change.
        let mut ping = support::hoppy_live_json(&["db", "ping", &id]);
        for secs in [2, 4, 8] {
            if ping.success || !ping.stderr.contains("423") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(secs));
            ping = support::hoppy_live_json(&["db", "ping", &id]);
        }
        assert!(ping.success, "ping failed: {}", ping.stderr);

        let live = support::hoppy_live_json(&["db", "live", "--id", &id]);
        assert!(live.success, "live failed: {}", live.stderr);
        assert!(live.json.as_ref().unwrap()["LiveMetrics"][&id]["State"].is_string());

        // v1, which has no replacement: must still know a v3 database.
        let versions = support::hoppy_live_json(&["db", "versions", &id]);
        assert!(versions.success, "versions failed: {}", versions.stderr);

        let revoke = support::hoppy_live_json(&["db", "token", "invalidate", "--db-id", &id]);
        assert!(revoke.success, "invalidate failed: {}", revoke.stderr);
    });
}
