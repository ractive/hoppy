//! CLI e2e coverage for the iter-75 account/admin command group:
//! `apikey list`, `billing {summary,payment-requests,invoice-pdf,
//! payment-request-pdf}`, `region list`, `country list`, `search`, and
//! `user audit`.

use super::support;

use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ---------------------------------------------------------------------------
// apikey list
// ---------------------------------------------------------------------------

#[tokio::test]
async fn apikey_list_redacts_by_default_table() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apikey"))
        .and(header("AccessKey", "test-api-key"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/apikey_list.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "table", "apikey", "list"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The raw key value must not appear; the placeholder must.
    assert!(
        !stdout.contains("a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6"),
        "raw key leaked into table output:\n{stdout}"
    );
    assert!(
        stdout.contains("<set, length="),
        "expected redaction placeholder, got:\n{stdout}"
    );
}

#[tokio::test]
async fn apikey_list_reveal_shows_raw_key() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apikey"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/apikey_list.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "apikey", "list", "--reveal"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        json["Items"][0]["Key"], "a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6",
        "expected raw key with --reveal"
    );
}

#[tokio::test]
async fn apikey_list_json_redacts_key_without_reveal() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apikey"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/apikey_list.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "apikey", "list"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let key = json["Items"][0]["Key"].as_str().unwrap();
    assert!(
        key.starts_with("<set, length="),
        "expected redacted key in JSON without --reveal, got: {key}"
    );
}

// ---------------------------------------------------------------------------
// billing summary + payment requests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn billing_summary_table() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing/summary"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/billing_summary.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "table", "billing", "summary"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Pull Zone ID"));
    assert!(stdout.contains("500123"));
}

#[tokio::test]
async fn billing_payment_requests_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing/payment-requests"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/billing_payment_requests.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "billing", "payment-requests"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(json.is_array());
    assert_eq!(json[0]["Id"], 90001);
    assert_eq!(json[1]["Paid"], false);
}

// ---------------------------------------------------------------------------
// billing records (iter-83)
// ---------------------------------------------------------------------------

/// A single billing record with a real payer email and a signed document
/// URL — defined inline (not under fixtures/) so redaction assertions have
/// an unambiguous secret to look for.
fn billing_records_body(document_download_url: &str) -> String {
    format!(
        r#"{{"BillingRecords":[{{"Id":4291069,"PaymentId":null,"Amount":12.5,"Payer":"customer@example.com","Timestamp":"2026-05-24T15:37:04","Type":2,"InvoiceAvailable":false,"DocumentDownloadUrl":"{document_download_url}","DetailedDocumentDownloadUrl":null}}]}}"#
    )
}

#[tokio::test]
async fn billing_records_table_redacts_payer_by_default() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            billing_records_body("https://billing.b-cdn.net/invoice/4291069?token=tok_secret"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "table", "billing", "records"])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("customer@example.com"),
        "raw payer leaked into table output:\n{stdout}"
    );
    assert!(
        stdout.contains("<set, length="),
        "expected redaction placeholder, got:\n{stdout}"
    );
    assert!(
        stdout.contains("CreditCard"),
        "expected friendly type name, got:\n{stdout}"
    );
}

#[tokio::test]
async fn billing_records_reveal_shows_raw_payer() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            billing_records_body("https://billing.b-cdn.net/invoice/4291069?token=tok_secret"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "table", "billing", "records", "--reveal"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("customer@example.com"),
        "expected raw payer with --reveal, got:\n{stdout}"
    );
}

#[tokio::test]
async fn billing_records_json_redacts_payer_and_document_url_by_default() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            billing_records_body("https://billing.b-cdn.net/invoice/4291069?token=tok_secret"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "billing", "records"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let payer = json[0]["Payer"].as_str().unwrap();
    assert!(
        payer.starts_with("<set, length="),
        "expected redacted payer in JSON, got: {payer}"
    );
    let url = json[0]["DocumentDownloadUrl"].as_str().unwrap();
    assert!(
        !url.contains("tok_secret"),
        "signed URL token leaked into JSON output: {url}"
    );
    assert_eq!(json[0]["Id"], 4291069);
}

#[tokio::test]
async fn billing_records_json_reveal_shows_raw_values() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            billing_records_body("https://billing.b-cdn.net/invoice/4291069?token=tok_secret"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "billing", "records", "--reveal"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json[0]["Payer"], "customer@example.com");
    assert!(
        json[0]["DocumentDownloadUrl"]
            .as_str()
            .unwrap()
            .contains("tok_secret")
    );
}

// ---------------------------------------------------------------------------
// receipt-pdf (signed-URL document download; iter-83)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn billing_receipt_pdf_downloads_document_via_signed_url() {
    let server = MockServer::start().await;
    let pdf: &[u8] = b"%PDF-1.4\n%mock receipt\n%%EOF\n";

    // The signed DocumentDownloadUrl is patched at test time to point back
    // at this mock server — fixtures/ stays untouched.
    let document_url = format!("{}/receipt/4291069?token=tok_secret", server.uri());
    Mock::given(method("GET"))
        .and(path("/billing"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(billing_records_body(&document_url), "application/json"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/receipt/4291069"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(pdf.to_vec(), "application/pdf"))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("receipt.pdf");
    let out_str = out_path.to_str().unwrap();

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args([
            "billing",
            "receipt-pdf",
            "--record-id",
            "4291069",
            "--output",
            out_str,
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let written = std::fs::read(&out_path).unwrap();
    assert_eq!(written, pdf);
}

#[tokio::test]
async fn billing_receipt_pdf_unknown_record_id_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            billing_records_body("https://billing.b-cdn.net/invoice/4291069?token=tok_secret"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("receipt.pdf");

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args([
            "billing",
            "receipt-pdf",
            "--record-id",
            "999999",
            "--output",
            out_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("billing records"),
        "expected a hint pointing at `billing records`, got: {stderr}"
    );
    assert!(
        !out_path.exists(),
        "output file must not be created on error"
    );
}

#[tokio::test]
async fn billing_receipt_pdf_missing_document_url_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"BillingRecords":[{"Id":42,"Amount":0,"Timestamp":"2026-01-01T00:00:00","Type":3,"InvoiceAvailable":true,"DocumentDownloadUrl":null}]}"#,
            "application/json",
        ))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("receipt.pdf");

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args([
            "billing",
            "receipt-pdf",
            "--record-id",
            "42",
            "--output",
            out_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no downloadable document"),
        "expected a clear no-document error, got: {stderr}"
    );
}

// ---------------------------------------------------------------------------
// invoice PDF downloads (streamed to file)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn billing_invoice_pdf_writes_file() {
    let server = MockServer::start().await;
    let pdf: &[u8] = b"%PDF-1.4\n%mock\n%%EOF\n";
    Mock::given(method("GET"))
        .and(path("/billing/summary/44001/pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(pdf.to_vec(), "application/pdf"))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("invoice.pdf");
    let out_str = out_path.to_str().unwrap();

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args([
            "billing",
            "invoice-pdf",
            "--record-id",
            "44001",
            "--output",
            out_str,
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let written = std::fs::read(&out_path).unwrap();
    assert_eq!(written, pdf);
    assert!(written.starts_with(b"%PDF"));
}

#[tokio::test]
async fn billing_invoice_pdf_404_points_at_receipt_pdf() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/billing/summary/4291069/pdf"))
        .respond_with(ResponseTemplate::new(404).set_body_raw(
            support::fixture("core/error_not_found_videolibrary.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("invoice.pdf");

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args([
            "billing",
            "invoice-pdf",
            "--record-id",
            "4291069",
            "--output",
            out_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("receipt-pdf"),
        "expected 404 message to point at `billing receipt-pdf`, got: {stderr}"
    );
}

#[tokio::test]
async fn billing_payment_request_pdf_writes_file() {
    let server = MockServer::start().await;
    let pdf: &[u8] = b"%PDF-1.5\n%mock pr\n%%EOF\n";
    Mock::given(method("GET"))
        .and(path("/billing/payment-request-invoice/90002/pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(pdf.to_vec(), "application/pdf"))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("pr.pdf");
    let out_str = out_path.to_str().unwrap();

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args([
            "billing",
            "payment-request-pdf",
            "--id",
            "90002",
            "--output",
            out_str,
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let written = std::fs::read(&out_path).unwrap();
    assert_eq!(written, pdf);
}

// ---------------------------------------------------------------------------
// region + country reference data
// ---------------------------------------------------------------------------

#[tokio::test]
async fn region_list_table() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/region"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/region_list.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "table", "region", "list"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Frankfurt"));
    assert!(stdout.contains("DE"));
}

#[tokio::test]
async fn country_list_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/country"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/country_list.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "country", "list"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(json.is_array());
    assert_eq!(json[0]["IsoCode"], "DE");
    assert_eq!(json[0]["IsEU"], true);
}

// ---------------------------------------------------------------------------
// global search
// ---------------------------------------------------------------------------

#[tokio::test]
async fn search_forwards_query_and_renders_results() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("search", "example"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            support::fixture("core/search_results.json"),
            "application/json",
        ))
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "table", "search", "example"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("PullZone"));
    assert!(stdout.contains("example-cdn"));
}

async fn get_json(server: &MockServer, url_path: &str, body: &str) {
    Mock::given(method("GET"))
        .and(path(url_path))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json"))
        .mount(server)
        .await;
}

/// Mocks for a container app "study2go" (endpoint zone 10, second zone 11) and a
/// database "study2go-db"; `/search` returns zone 11 and a DNS zone.
async fn mount_search_world(server: &MockServer) {
    get_json(
        server,
        "/search",
        r#"{"Query":"study2go","Total":2,"From":0,"Size":20,"SearchResults":[
            {"Type":"dns","Id":5,"Name":"study2go.ch"},
            {"Type":"cdn","Id":11,"Name":"study2go"}]}"#,
    )
    .await;
    get_json(
        server,
        "/apps",
        r#"{"items":[{"id":"app1","name":"Study2Go","status":"active"},{"id":"app2","name":"other","status":"active"}],"meta":{"totalItems":2},"cursor":null}"#,
    )
    .await;
    get_json(
        server,
        "/apps/app1/endpoints",
        r#"{"items":[{"id":"e","displayName":"cdn","publicHost":"x.b-cdn.net","type":"cdn","isSslEnabled":true,"pullZoneId":"10","portMappings":[]}],"meta":{"totalItems":1},"cursor":null}"#,
    )
    .await;
    let mut zone: serde_json::Value =
        serde_json::from_str(&support::fixture("core/pullzone_get_magic_container.json")).unwrap();
    zone["MagicContainersAppId"] = "app1".into();
    zone["Id"] = 10.into();
    zone["Name"] = "mc-endpoint-zone".into();
    get_json(server, "/pullzone/10", &zone.to_string()).await;
    zone["Id"] = 11.into();
    zone["Name"] = "study2go".into();
    get_json(server, "/pullzone/11", &zone.to_string()).await;
    get_json(
        server,
        "/v3/databases",
        r#"{"Items":[
            {"Name":"study2go-db","Id":"db_1","Url":"libsql://x","BlockReads":false,"BlockWrites":false,"SizeMaxBytes":1,"CurrentSizeBytes":1,"StorageRegion":"eu-west-1","PrimaryRegions":["DE"],"ReplicasRegions":[]},
            {"Name":"unrelated","Id":"db_2","Url":"libsql://y","BlockReads":false,"BlockWrites":false,"SizeMaxBytes":1,"CurrentSizeBytes":1,"StorageRegion":"eu-west-1","PrimaryRegions":["DE"],"ReplicasRegions":[]}],
            "CurrentPage":1,"TotalItems":2,"HasMoreItems":false}"#,
    )
    .await;
}

#[tokio::test]
async fn search_adds_containers_databases_and_app_zones() {
    let server = MockServer::start().await;
    mount_search_world(&server).await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "search", "study2go"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    // The /search envelope is unchanged.
    assert_eq!(json["Total"], 2);
    assert_eq!(json["SearchResults"].as_array().unwrap().len(), 2);
    // Extras: container, zone 10 (zone 11 is already a server hit), db.
    let extra: Vec<(String, String)> = json["ExtraResults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["Type"].as_str().unwrap().to_owned(),
                e["Id"].to_string().trim_matches('"').to_owned(),
            )
        })
        .collect();
    assert_eq!(
        extra,
        vec![
            ("container".to_owned(), "app1".to_owned()),
            ("cdn".to_owned(), "10".to_owned()),
            ("db".to_owned(), "db_1".to_owned()),
        ]
    );

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "table", "search", "study2go"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    for needle in ["dns", "container", "db_1", "mc-endpoint-zone"] {
        assert!(stdout.contains(needle), "missing {needle}: {stdout}");
    }
    assert!(!stdout.contains("unrelated"), "{stdout}");
}

#[tokio::test]
async fn search_server_only_makes_a_single_request() {
    let server = MockServer::start().await;
    get_json(
        &server,
        "/search",
        r#"{"Query":"study2go","Total":1,"From":0,"Size":20,"SearchResults":[{"Type":"dns","Id":5,"Name":"study2go.ch"}]}"#,
    )
    .await;
    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "search", "--server-only", "study2go"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(json.get("ExtraResults").is_none());
    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 1, "{received:?}");
}

#[tokio::test]
async fn search_client_side_failures_warn_without_failing() {
    let server = MockServer::start().await;
    get_json(
        &server,
        "/search",
        r#"{"Query":"x","Total":1,"From":0,"Size":20,"SearchResults":[{"Type":"dns","Id":5,"Name":"x.ch"}]}"#,
    )
    .await;
    // /apps and /v3/databases are unmocked (404).
    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "search", "x"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("warning: could not search container apps"),
        "{stderr}"
    );
    assert!(
        stderr.contains("warning: could not search databases"),
        "{stderr}"
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["SearchResults"].as_array().unwrap().len(), 1);
    assert!(json.get("ExtraResults").is_none());
}

// ---------------------------------------------------------------------------
// user audit log
// ---------------------------------------------------------------------------

#[tokio::test]
async fn user_audit_forwards_filters_and_renders() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user/audit/2026-07-01"))
        .and(query_param("ResourceType", "PullZone"))
        .and(query_param("Order", "Descending"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(support::fixture("core/user_audit.json"), "application/json"),
        )
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args([
            "--format",
            "table",
            "user",
            "audit",
            "--date",
            "2026-07-01",
            "--resource-type",
            "PullZone",
            "--order",
            "descending",
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Update"));
    assert!(stdout.contains("PullZone"));
}

#[tokio::test]
async fn user_audit_json_includes_pagination_fields() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user/audit/2026-07-01"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(support::fixture("core/user_audit.json"), "application/json"),
        )
        .mount(&server)
        .await;

    let output = support::hoppy_mock_cmd("test-api-key", &server.uri())
        .args(["--format", "json", "user", "audit", "--date", "2026-07-01"])
        .output()
        .unwrap();

    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["HasMoreData"], true);
    assert!(json["Logs"].is_array());
    assert_eq!(json["ContinuationToken"], "next-page-token-abc");
}

// ---------------------------------------------------------------------------
// Live API smoke tests (feature-gated)
// ---------------------------------------------------------------------------

#[cfg(feature = "live-api")]
#[test]
fn live_apikey_list() {
    let result = support::hoppy_live_json(&["apikey", "list"]);
    assert!(
        result.success,
        "apikey list failed — stderr: {}",
        result.stderr
    );
    let json = result.json.as_ref().unwrap();
    assert!(json["Items"].is_array(), "expected an Items array");
}

#[cfg(feature = "live-api")]
#[test]
fn live_region_list() {
    let result = support::hoppy_live_json(&["region", "list"]);
    assert!(
        result.success,
        "region list failed — stderr: {}",
        result.stderr
    );
    assert!(
        result.json.as_ref().unwrap().is_array(),
        "expected a JSON array of regions"
    );
}

#[cfg(feature = "live-api")]
#[test]
fn live_country_list() {
    let result = support::hoppy_live_json(&["country", "list"]);
    assert!(
        result.success,
        "country list failed — stderr: {}",
        result.stderr
    );
    assert!(
        result.json.as_ref().unwrap().is_array(),
        "expected a JSON array of countries"
    );
}
