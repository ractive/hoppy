//! CLI e2e coverage for scoped API keys: the `apikey scoped` commands, and how
//! the other commands behave when `BUNNY_API_KEY` is itself a scoped key.

use super::support;

use assert_cmd::Command;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SCOPED_KEY: &str = "bnyscpd_aB3-dE6_gH9jK2mN5pQ8rS1tU4vW7xY0zA3bC6dE9fG2h";

fn fixture_response(status: u16, name: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(support::fixture(name), "application/json")
}

async fn mock(server: &MockServer, verb: &str, at: &str, response: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(response)
        .mount(server)
        .await;
}

fn scoped_cmd(server: &MockServer) -> Command {
    support::hoppy_mock_cmd(SCOPED_KEY, &server.uri())
}

fn run(cmd: &mut Command, args: &[&str]) -> (bool, String, String) {
    let out = cmd.args(args).output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// ---------------------------------------------------------------------------
// apikey scoped
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_and_get_show_scope() {
    let server = MockServer::start().await;
    mock(
        &server,
        "GET",
        "/apikey/scoped",
        fixture_response(200, "core/scoped_apikey_list.json"),
    )
    .await;
    mock(
        &server,
        "GET",
        "/apikey/scoped/k1AbCdEfGhIj",
        fixture_response(200, "core/scoped_apikey_get.json"),
    )
    .await;
    let cmd = || support::hoppy_mock_cmd("test-api-key", &server.uri());

    let (ok, stdout, _) = run(
        &mut cmd(),
        &["--format", "table", "apikey", "scoped", "list"],
    );
    assert!(ok);
    assert!(stdout.contains("pullzone=12345"), "{stdout}");
    assert!(stdout.contains("never"), "{stdout}");

    let (ok, stdout, _) = run(
        &mut cmd(),
        &["--format", "json", "apikey", "scoped", "list"],
    );
    assert!(ok);
    let list: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(list["Items"][1]["GlobalAllow"], true);

    for format in ["json", "table", "text"] {
        let (ok, stdout, _) = run(
            &mut cmd(),
            &[
                "--format",
                format,
                "apikey",
                "scoped",
                "get",
                "k1AbCdEfGhIj",
            ],
        );
        assert!(ok);
        assert!(stdout.contains("purge-from-ci"), "{format}: {stdout}");
        let resources = if format == "json" {
            "12345"
        } else {
            "pullzone=12345"
        };
        assert!(stdout.contains(resources), "{format}: {stdout}");
    }
}

#[tokio::test]
async fn permissions_lists_every_grantable_permission() {
    let server = MockServer::start().await;
    mock(
        &server,
        "GET",
        "/apikey/scoped/permissions",
        fixture_response(200, "core/scoped_apikey_permissions.json"),
    )
    .await;
    let (ok, stdout, _) = run(
        &mut support::hoppy_mock_cmd("test-api-key", &server.uri()),
        &["--format", "table", "apikey", "scoped", "permissions"],
    );
    assert!(ok);
    for expected in ["Billing.Read", "PullZone.Purge", "pullzone"] {
        assert!(stdout.contains(expected), "missing {expected}: {stdout}");
    }
}

#[tokio::test]
async fn create_prints_the_key_once_but_not_in_debug_output() {
    let server = MockServer::start().await;
    let catalogue = fixture_response(200, "core/scoped_apikey_permissions.json");
    mock(&server, "GET", "/apikey/scoped/permissions", catalogue).await;
    Mock::given(method("POST"))
        .and(path("/apikey/scoped"))
        .and(header("AccessKey", "test-api-key"))
        .and(body_json(json!({
            "Name": "ci",
            "ValidIps": ["203.0.113.0/24"],
            "Expiry": "2027-03-31T00:00:00Z",
            "Permissions": ["PullZone.Purge", "DnsZone.Read"],
            "Resources": {"pullzone": ["1", "2"], "dnszone": ["*"]},
            "GlobalAllow": false,
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"Id": "new1", "Key": SCOPED_KEY})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (ok, stdout, stderr) = run(
        &mut support::hoppy_mock_cmd("test-api-key", &server.uri()),
        &[
            "--format",
            "json",
            "--debug",
            "apikey",
            "scoped",
            "create",
            "--name",
            "ci",
            "--expiry",
            "2027-03-31",
            "--permission",
            "PullZone.Purge,DnsZone.Read",
            "--resource",
            "pullzone=1,2",
            "--resource",
            "dnszone=all",
            "--valid-ip",
            "203.0.113.0/24",
        ],
    );
    assert!(ok, "{stderr}");
    let created: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(created["Key"], SCOPED_KEY);
    assert_eq!(created["Id"], "new1");
    assert!(
        !stderr.contains(SCOPED_KEY),
        "key leaked to --debug: {stderr}"
    );
    assert!(stderr.contains("never shows it again"), "{stderr}");
}

/// The recorded fixture must not contain the key the CLI printed.
#[tokio::test]
async fn create_does_not_record_the_key() {
    let server = MockServer::start().await;
    mock(
        &server,
        "POST",
        "/apikey/scoped",
        ResponseTemplate::new(200).set_body_json(json!({"Id": "new1", "Key": SCOPED_KEY})),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (ok, stdout, stderr) = run(
        &mut support::hoppy_mock_cmd("test-api-key", &server.uri()),
        &[
            "--record",
            dir.path().to_str().unwrap(),
            "apikey",
            "scoped",
            "create",
            "--name",
            "ci",
            "--no-expiry",
            "--global-allow",
        ],
    );
    assert!(ok, "{stderr}");
    assert!(stdout.contains(SCOPED_KEY));
    let recorded =
        std::fs::read_to_string(dir.path().join("core/POST_apikey_scoped.json")).unwrap();
    assert!(!recorded.contains("bnyscpd_"), "{recorded}");
}

#[test]
fn create_refuses_ambiguous_requests() {
    let base = ["apikey", "scoped", "create", "--name", "x"];
    let cases: &[(&[&str], &str)] = &[
        // No expiry decision.
        (&["--global-allow"], "--expiry"),
        // Nothing granted.
        (&["--no-expiry"], "--permission"),
        // A permission the key could never use.
        (
            &["--no-expiry", "--permission", "PullZone.Read"],
            "--resource pullzone=all",
        ),
        (
            &[
                "--no-expiry",
                "--permission",
                "PullZone.Read",
                "--resource",
                "pullzone=",
            ],
            "<type>=<id>",
        ),
        (
            &[
                "--no-expiry",
                "--permission",
                "PullZone.Read",
                "--resource",
                "pullzone=1,all",
            ],
            "cannot be combined",
        ),
        (
            &[
                "--no-expiry",
                "--permission",
                "PullZone.Read",
                "--resource",
                "pullzone=1",
                "--resource",
                "pullzone=all",
            ],
            "cannot be combined",
        ),
        (
            &[
                "--no-expiry",
                "--global-allow",
                "--permission",
                "PullZone.Read",
            ],
            "cannot be used with",
        ),
    ];
    for (extra, expected) in cases {
        let mut cmd = support::hoppy_mock_cmd("test-api-key", "http://127.0.0.1:9");
        let (ok, _, stderr) = run(cmd.args(base), extra);
        assert!(!ok, "accepted {extra:?}");
        assert!(stderr.contains(expected), "{extra:?}: {stderr}");
    }
}

#[tokio::test]
async fn copy_sends_only_overrides_and_delete_needs_confirmation() {
    let server = MockServer::start().await;
    mock_source_key(
        &server,
        serde_json::from_str(&support::fixture("core/scoped_apikey_get.json")).unwrap(),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/apikey/scoped/k1/copy"))
        .and(body_json(
            json!({"Name": "k2", "Resources": {"pullzone": ["9"]}, "GlobalAllow": false}),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"Id": "k2id", "Key": SCOPED_KEY})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/apikey/scoped/k1"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let cmd = || support::hoppy_mock_cmd("test-api-key", &server.uri());

    let (ok, stdout, stderr) = run(
        &mut cmd(),
        &[
            "apikey",
            "scoped",
            "copy",
            "k1",
            "--name",
            "k2",
            "--resource",
            "pullzone=9",
        ],
    );
    assert!(ok, "{stderr}");
    assert!(stdout.contains(SCOPED_KEY));

    let (ok, _, stderr) = run(
        cmd().write_stdin("n\n"),
        &["apikey", "scoped", "delete", "k1"],
    );
    assert!(ok);
    assert!(stderr.contains("Aborted"), "{stderr}");
    let (ok, _, _) = run(&mut cmd(), &["--yes", "apikey", "scoped", "delete", "k1"]);
    assert!(ok);
    // `expect(1)` on the DELETE mock proves the aborted run sent nothing.
}

/// Source key `k1` and the permission catalogue, which `copy` reads to check a
/// restricted copy.
async fn mock_source_key(server: &MockServer, key: Value) {
    let source = ResponseTemplate::new(200).set_body_json(key);
    mock(server, "GET", "/apikey/scoped/k1", source).await;
    let catalogue = fixture_response(200, "core/scoped_apikey_permissions.json");
    mock(server, "GET", "/apikey/scoped/permissions", catalogue).await;
}

const COPY: [&str; 6] = ["apikey", "scoped", "copy", "k1", "--name", "k2"];

/// A copy inherits `GlobalAllow`, so a restricted copy must switch it off.
#[tokio::test]
async fn restricted_copy_of_a_full_access_key_drops_full_access() {
    let server = MockServer::start().await;
    mock_source_key(&server, json!({"Id": "k1", "GlobalAllow": true})).await;
    Mock::given(method("POST"))
        .and(path("/apikey/scoped/k1/copy"))
        .and(body_json(json!({
            "Name": "k2", "Permissions": ["PullZone.Read"],
            "Resources": {"pullzone": ["1"]}, "GlobalAllow": false
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"Id": "k2id", "Key": SCOPED_KEY})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let cmd = || support::hoppy_mock_cmd("test-api-key", &server.uri());

    let scope = ["--resource", "pullzone=1"];
    let (ok, _, stderr) = run(
        cmd().args(COPY).args(scope),
        &["--permission", "PullZone.Read"],
    );
    assert!(ok, "{stderr}");

    let (ok, _, stderr) = run(cmd().args(COPY), &scope);
    assert!(!ok);
    assert!(stderr.contains("full access"), "{stderr}");
}

/// No POST is mocked: a refused request must not reach bunny.net.
#[tokio::test]
async fn permissions_that_would_grant_nothing_are_refused() {
    let server = MockServer::start().await;
    mock_source_key(
        &server,
        json!({"Id": "k1", "Permissions": ["pullzone.read"],
               "Resources": {"pullzone": [{"Id": "1"}]}}),
    )
    .await;
    let cmd = || support::hoppy_mock_cmd("test-api-key", &server.uri());

    let create = ["apikey", "scoped", "create", "--name", "x", "--no-expiry"];
    let (ok, _, stderr) = run(
        cmd().args(create),
        &[
            "--permission",
            "PullZone.Create",
            "--resource",
            "pullzone=1",
        ],
    );
    assert!(!ok);
    assert!(stderr.contains("only works on all resources"), "{stderr}");

    let (ok, _, stderr) = run(cmd().args(COPY), &["--permission", "PullZone.Create"]);
    assert!(!ok);
    assert!(stderr.contains("only works on all resources"), "{stderr}");

    let (ok, _, stderr) = run(cmd().args(COPY), &["--permission", "DnsZone.Read"]);
    assert!(!ok);
    assert!(stderr.contains("--resource dnszone=all"), "{stderr}");
}

// ---------------------------------------------------------------------------
// BUNNY_API_KEY is a scoped key
// ---------------------------------------------------------------------------

#[tokio::test]
async fn auth_check_accepts_a_scoped_key_without_billing_permission() {
    let server = MockServer::start().await;
    mock(
        &server,
        "GET",
        "/billing",
        fixture_response(403, "core/error_scoped_key_forbidden.json"),
    )
    .await;
    let (ok, stdout, _) = run(
        &mut scoped_cmd(&server),
        &["--format", "json", "auth", "check"],
    );
    assert!(ok);
    let v: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["ApiKey"], "recognised");
    assert_eq!(v["BillingAccess"], false);

    let (ok, stdout, _) = run(
        &mut scoped_cmd(&server),
        &["--format", "table", "auth", "check"],
    );
    assert!(ok);
    assert!(stdout.contains("recognised (scoped)"), "{stdout}");
}

#[tokio::test]
async fn auth_check_rejects_an_invalid_scoped_key_with_a_tip() {
    let server = MockServer::start().await;
    mock(
        &server,
        "GET",
        "/billing",
        ResponseTemplate::new(401).set_body_json(json!({
            "ErrorKey": "authentication.failed", "Field": null,
            "Message": "Authentication is required."
        })),
    )
    .await;
    let (ok, _, stderr) = run(&mut scoped_cmd(&server), &["auth", "check"]);
    assert!(!ok);
    assert!(
        stderr.contains("tip: BUNNY_API_KEY is a scoped key"),
        "{stderr}"
    );
    assert!(!stderr.contains(SCOPED_KEY));

    // The same failure with the account key gets no scoped-key advice.
    let mut account = support::hoppy_mock_cmd("test-api-key", &server.uri());
    let (ok, _, stderr) = run(&mut account, &["auth", "check"]);
    assert!(!ok);
    assert!(!stderr.contains("scoped"), "{stderr}");
}

#[tokio::test]
async fn forbidden_error_is_readable_and_explained() {
    let server = MockServer::start().await;
    mock(
        &server,
        "GET",
        "/storagezone",
        fixture_response(403, "core/error_scoped_key_forbidden.json"),
    )
    .await;
    let (ok, _, stderr) = run(&mut scoped_cmd(&server), &["storage-zone", "list"]);
    assert!(!ok);
    assert!(stderr.contains("scopedApiKey.forbidden"), "{stderr}");
    assert!(
        stderr.contains("access to all resources of a type"),
        "{stderr}"
    );
}

/// `BUNNY_STORAGE_KEY` and `BUNNY_STREAM_KEY` win over the scoped key, so the tip
/// must not blame `BUNNY_API_KEY` when bunny.net rejects one of them.
#[tokio::test]
async fn tip_names_the_key_that_was_rejected() {
    let server = MockServer::start().await;
    let unauthorized = || {
        ResponseTemplate::new(401)
            .set_body_json(json!({"HttpCode": 401, "Message": "Unauthorized"}))
    };
    mock(&server, "GET", "/my-zone/", unauthorized()).await;
    mock(&server, "GET", "/library/77/videos", unauthorized()).await;
    let cases: [(&str, &str, &[&str]); 2] = [
        (
            "BUNNY_STORAGE_KEY",
            "BUNNY_STORAGE_URL",
            &["storage", "ls", "--zone", "my-zone", "--remote-path", "/"],
        ),
        (
            "BUNNY_STREAM_KEY",
            "BUNNY_STREAM_URL",
            &["stream", "video", "list", "--library-id", "77"],
        ),
    ];
    for (key_var, url_var, args) in cases {
        let (ok, _, stderr) = run(
            scoped_cmd(&server)
                .env(key_var, "wrong")
                .env(url_var, server.uri()),
            args,
        );
        assert!(!ok);
        assert!(stderr.contains(&format!("rejected {key_var}")), "{stderr}");
        assert!(!stderr.contains("is a scoped key"), "{stderr}");
    }
}

#[tokio::test]
async fn script_errors_are_explained_too() {
    let server = MockServer::start().await;
    let body = fixture_response(401, "compute/error_unauthorized.json");
    mock(&server, "GET", "/compute/script", body).await;
    let (ok, _, stderr) = run(&mut scoped_cmd(&server), &["script", "list"]);
    assert!(!ok);
    assert!(
        stderr.contains("401 (unauthorized): Invalid API key"),
        "{stderr}"
    );
    assert!(stderr.contains("is a scoped key"), "{stderr}");
}

/// The library's own `ApiKey` is hidden from a read-only scoped key, but the
/// Stream API takes the scoped key itself.
#[tokio::test]
async fn stream_uses_the_scoped_key_directly() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/library/77/videos"))
        .and(header("AccessKey", SCOPED_KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [], "currentPage": 1, "totalItems": 0, "itemsPerPage": 100
        })))
        .expect(1)
        .mount(&server)
        .await;
    let (ok, _, stderr) = run(
        scoped_cmd(&server).env("BUNNY_STREAM_URL", server.uri()),
        &["stream", "video", "list", "--library-id", "77"],
    );
    assert!(ok, "{stderr}");
}

/// Resumable uploads sign with the library's key. Without it the command must
/// fail before it creates a video.
#[tokio::test]
async fn resumable_upload_without_library_key_creates_no_video() {
    let server = MockServer::start().await;
    let mut library: Value =
        serde_json::from_str(&support::fixture("core/videolibrary_get.json")).unwrap();
    library["ApiKey"] = Value::Null;
    mock(
        &server,
        "GET",
        "/videolibrary/77",
        ResponseTemplate::new(200).set_body_json(library),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/library/77/videos"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clip.mp4");
    std::fs::write(&file, b"x").unwrap();
    let (ok, _, stderr) = run(
        scoped_cmd(&server).env("BUNNY_STREAM_URL", server.uri()),
        &[
            "stream",
            "video",
            "upload",
            "--library-id",
            "77",
            "--file",
            file.to_str().unwrap(),
            "--resumable",
            "--state-dir",
            dir.path().to_str().unwrap(),
        ],
    );
    assert!(!ok);
    assert!(stderr.contains("BUNNY_STREAM_KEY"), "{stderr}");
}

/// With only `StorageZone.Read`, bunny leaves `Password` empty: reads use the
/// read-only password, writes explain what is missing.
#[tokio::test]
async fn storage_reads_fall_back_to_the_read_only_password() {
    let server = MockServer::start().await;
    mock(
        &server,
        "GET",
        "/storagezone",
        ResponseTemplate::new(200).set_body_json(json!({
            "Items": [{"Id": 1, "UserId": "u", "Name": "my-zone", "Password": null,
                       "ReadOnlyPassword": "ro-password"}],
            "CurrentPage": 1, "TotalItems": 1, "HasMoreItems": false
        })),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/my-zone/"))
        .and(header("AccessKey", "ro-password"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    let cmd = || {
        let mut c = scoped_cmd(&server);
        c.env("BUNNY_STORAGE_URL", server.uri());
        c
    };
    let (ok, _, stderr) = run(
        &mut cmd(),
        &["storage", "ls", "--zone", "my-zone", "--remote-path", "/"],
    );
    assert!(ok, "{stderr}");

    let (ok, _, stderr) = run(
        &mut cmd(),
        &[
            "--yes",
            "storage",
            "rm",
            "--zone",
            "my-zone",
            "--remote-path",
            "a.txt",
        ],
    );
    assert!(!ok);
    assert!(stderr.contains("StorageZone.Update"), "{stderr}");
}

#[tokio::test]
async fn database_tips_tell_v1_from_a_missing_permission() {
    let server = MockServer::start().await;
    let detail = "You are not allowed to perform this action";
    mock(
        &server,
        "GET",
        "/v1/groups",
        ResponseTemplate::new(403).set_body_json(json!({"error": detail})),
    )
    .await;
    mock(
        &server,
        "GET",
        "/v3/databases",
        ResponseTemplate::new(403).set_body_json(json!({
            "type": "about:blank", "title": "Forbidden", "status": 403, "detail": detail
        })),
    )
    .await;
    let (ok, _, stderr) = run(&mut scoped_cmd(&server), &["db", "group", "list"]);
    assert!(!ok);
    assert!(stderr.contains("rejects scoped keys"), "{stderr}");
    let (ok, _, stderr) = run(&mut scoped_cmd(&server), &["db", "list"]);
    assert!(!ok);
    assert!(stderr.contains("`Database` permission"), "{stderr}");

    // `db group create` reads the regions from v3 before it gets to v1.
    mock(
        &server,
        "GET",
        "/v3/config",
        ResponseTemplate::new(403).set_body_json(json!({"title": "Forbidden", "detail": detail})),
    )
    .await;
    let args = [
        "db",
        "group",
        "create",
        "--display-name",
        "EU",
        "--storage-region",
        "eu-west-1",
        "--primary-region",
        "DE",
    ];
    let (ok, _, stderr) = run(&mut scoped_cmd(&server), &args);
    assert!(!ok);
    assert!(
        stderr.contains("`db group`") && stderr.contains("only with the account API key"),
        "{stderr}"
    );
}
