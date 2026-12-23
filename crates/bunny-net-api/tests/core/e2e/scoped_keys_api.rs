//! e2e coverage for the scoped API key endpoints (`/apikey/scoped`) and the
//! error body bunny sends when a scoped key lacks a permission.

use std::collections::BTreeMap;

use bunny_net_api::core::{ApiError, CopyScopedApiKey, CoreClient, CreateScopedApiKey};
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FIXTURE_LIST: &str = include_str!("../../../../../fixtures/core/scoped_apikey_list.json");
const FIXTURE_GET: &str = include_str!("../../../../../fixtures/core/scoped_apikey_get.json");
const FIXTURE_PERMISSIONS: &str =
    include_str!("../../../../../fixtures/core/scoped_apikey_permissions.json");
const FIXTURE_FORBIDDEN: &str =
    include_str!("../../../../../fixtures/core/error_scoped_key_forbidden.json");

fn json(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn client(server: &MockServer) -> CoreClient {
    CoreClient::with_base_url("test-api-key", server.uri())
}

#[tokio::test]
async fn list_parses_restricted_and_global_keys() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apikey/scoped"))
        .and(header("AccessKey", "test-api-key"))
        .and(query_param("page", "1"))
        .and(query_param("perPage", "1000"))
        .respond_with(json(200, FIXTURE_LIST))
        .expect(1)
        .mount(&server)
        .await;

    let list = client(&server)
        .list_scoped_api_keys(None, None)
        .await
        .unwrap();
    let resources = list.items[0].resources.as_ref().unwrap();
    assert_eq!(resources["pullzone"][0].id.as_deref(), Some("12345"));
    assert!(!list.items[0].global_allow);
    assert!(list.items[1].global_allow);
    assert!(list.items[1].expiry.is_none());
}

#[tokio::test]
async fn get_escapes_the_id() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apikey/scoped/a%2Fb"))
        .respond_with(json(200, FIXTURE_GET))
        .expect(1)
        .mount(&server)
        .await;

    let key = client(&server).get_scoped_api_key("a/b").await.unwrap();
    assert_eq!(key.name.as_deref(), Some("purge-from-ci"));
}

#[tokio::test]
async fn permissions_are_keyed_by_resource_type() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apikey/scoped/permissions"))
        .respond_with(json(200, FIXTURE_PERMISSIONS))
        .mount(&server)
        .await;

    let types = client(&server)
        .list_scoped_api_key_permissions()
        .await
        .unwrap();
    let pull_zone = types["PullZone"].permissions.as_ref().unwrap();
    assert!(pull_zone["PullZone.Create"].wildcard_only);
    assert!(!pull_zone["PullZone.Purge"].wildcard_only);
}

#[tokio::test]
async fn create_copy_and_delete_send_the_documented_requests() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/apikey/scoped"))
        .and(body_json(serde_json::json!({
            "Name": "ci",
            "Permissions": ["PullZone.Purge"],
            "Resources": {"pullzone": ["12345"]},
            "GlobalAllow": false,
        })))
        .respond_with(json(200, r#"{"Id":"new1","Key":"bnyscpd_created"}"#))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/apikey/scoped/new1/copy"))
        .and(body_json(serde_json::json!({"Name": "ci-2"})))
        .respond_with(json(200, r#"{"Id":"new2","Key":"bnyscpd_copied"}"#))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/apikey/scoped/new2"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let c = client(&server);
    let created = c
        .create_scoped_api_key(&CreateScopedApiKey {
            name: "ci".to_owned(),
            permissions: vec!["PullZone.Purge".to_owned()],
            resources: BTreeMap::from([("pullzone".to_owned(), vec!["12345".to_owned()])]),
            ..CreateScopedApiKey::default()
        })
        .await
        .unwrap();
    assert_eq!(created.key.as_deref(), Some("bnyscpd_created"));
    let copied = c
        .copy_scoped_api_key(
            "new1",
            &CopyScopedApiKey {
                name: "ci-2".to_owned(),
                ..CopyScopedApiKey::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(copied.id.as_deref(), Some("new2"));
    c.delete_scoped_api_key("new2").await.unwrap();
}

/// bunny answers with camelCase keys here, unlike its usual PascalCase.
#[tokio::test]
async fn camel_case_forbidden_body_is_not_lost() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/pullzone/1"))
        .respond_with(json(403, FIXTURE_FORBIDDEN))
        .mount(&server)
        .await;

    let err = client(&server).get_pull_zone(1).await.unwrap_err();
    let api_err = err.downcast_ref::<ApiError>().unwrap();
    assert_eq!(api_err.status_code, 403);
    assert_eq!(api_err.error_key, "scopedApiKey.forbidden");
    assert!(api_err.message.contains("does not have permission"));
}

/// Secrets are withheld from read-only scoped keys; the rest of the resource
/// must still parse, whether the field is null, empty or missing.
#[test]
fn resources_parse_without_their_secrets() {
    use bunny_net_api::core::{PullZone, StorageZone, VideoLibrary};

    fn withhold(fixture: &str, field: &str) -> serde_json::Value {
        let mut v: serde_json::Value = serde_json::from_str(fixture).unwrap();
        v[field] = serde_json::Value::Null;
        v
    }
    let pz = include_str!("../../../../../fixtures/core/pullzone_get.json");
    let pz: PullZone = serde_json::from_value(withhold(pz, "ZoneSecurityKey")).unwrap();
    assert_eq!(pz.zone_security_key, "");
    let sz = include_str!("../../../../../fixtures/core/storagezone_get.json");
    let sz: StorageZone = serde_json::from_value(withhold(sz, "Password")).unwrap();
    assert_eq!(sz.password, "");
    let vl = include_str!("../../../../../fixtures/core/videolibrary_get.json");
    let vl: VideoLibrary = serde_json::from_value(withhold(vl, "ApiKey")).unwrap();
    assert_eq!(vl.api_key, "");
}
