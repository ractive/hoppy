use anyhow::{Result, bail};
use bunny_net_api::compute::ComputeClient;
use bunny_net_api::containers::ContainersClient;
use bunny_net_api::core::{CoreClient, is_scoped_api_key};
use bunny_net_api::database::DatabaseClient;
use bunny_net_api::logging::LoggingClient;
use bunny_net_api::origin_errors::OriginErrorsClient;
use bunny_net_api::shield::ShieldClient;
use std::env;

/// Bundled client-construction flags, threaded from the global CLI flags
/// down to each domain client factory below (and the two ad-hoc builders in
/// `commands/storage.rs` and `commands/stream.rs`).
///
/// Kept separate from [`crate::redact::RedactConfig`], which governs output
/// redaction rather than client construction.
#[derive(Debug, Clone, Copy)]
pub struct ClientOpts<'a> {
    /// `--debug`: log HTTP requests/responses to stderr.
    pub debug: bool,
    /// `--dry-run`: block mutating requests at the client layer.
    pub dry_run: bool,
    /// Effective `--record` directory (see [`get_record_dir`]).
    pub record: Option<&'a str>,
    /// `--reveal`: show secret field values in `--debug` output instead of
    /// redacting them.
    pub reveal_secrets: bool,
}

/// Resolve the effective record directory.
///
/// Returns the explicit `--record <DIR>` flag value if set, else the
/// `HOPPY_RECORD_DIR` environment variable when non-empty, else `None`.
/// Lets the `live-api` E2E suite refresh fixtures without threading the
/// flag through every test command.
pub fn get_record_dir(explicit: Option<&str>) -> Option<String> {
    if let Some(dir) = explicit
        && !dir.is_empty()
    {
        return Some(dir.to_string());
    }
    match env::var("HOPPY_RECORD_DIR") {
        Ok(dir) if !dir.is_empty() => Some(dir),
        _ => None,
    }
}

/// Read the bunny.net API key from the BUNNY_API_KEY environment variable.
pub fn get_api_key() -> Result<String> {
    match env::var("BUNNY_API_KEY") {
        Ok(key) if !key.is_empty() => Ok(key),
        _ => bail!(
            "BUNNY_API_KEY environment variable is not set.\n\
             Set it with: export BUNNY_API_KEY=your-api-key"
        ),
    }
}

/// Explain an auth failure that a scoped API key may have caused.
///
/// `error` is the full rendered error chain: each bunny.net service words its
/// 401/403 differently, so there is no common type to match on. Returns `None`
/// when `BUNNY_API_KEY` is not a scoped key or the error is about something
/// else.
pub fn scoped_key_tip(error: &str) -> Option<&'static str> {
    let key = env::var("BUNNY_API_KEY").ok()?;
    if !is_scoped_api_key(&key) {
        return None;
    }
    match credential_used(error, get_stream_key().is_some()) {
        Credential::Account => explain_scoped_key_error(error),
        Credential::Storage => (get_storage_key().is_some() && is_auth_error(error)).then_some(
            "the Storage API rejected BUNNY_STORAGE_KEY, not BUNNY_API_KEY; it must be the \
             password of this storage zone",
        ),
        Credential::Stream => (get_stream_key().is_some() && is_auth_error(error)).then_some(
            "the Stream API rejected BUNNY_STREAM_KEY, not BUNNY_API_KEY; it must be the \
             API key of this library",
        ),
    }
}

/// The credential a failed request was sent with.
#[derive(Debug, PartialEq, Eq)]
enum Credential {
    /// `BUNNY_API_KEY`
    Account,
    /// A storage zone password
    Storage,
    /// A video library's own key
    Stream,
}

/// Tell from the error text which credential the failed request used.
///
/// The Storage API only takes zone passwords and resumable (TUS) uploads only
/// the library's own key. Other Stream API calls send the scoped key itself
/// unless `BUNNY_STREAM_KEY` is set.
fn credential_used(error: &str, stream_key_set: bool) -> Credential {
    if error.contains("Storage API ") {
        Credential::Storage
    } else if error.contains("TUS ") || (stream_key_set && error.contains("Stream API ")) {
        Credential::Stream
    } else {
        Credential::Account
    }
}

/// Whether the error text reports a 401 or 403.
fn is_auth_error(error: &str) -> bool {
    [
        "authentication.failed",
        "Authorization has been denied",
        "HTTP 401",
        "HTTP 403",
        "status 401",
        "status 403",
        "error 401",
        "error 403",
    ]
    .iter()
    .any(|needle| error.contains(needle))
}

fn explain_scoped_key_error(error: &str) -> Option<&'static str> {
    let has = |needles: &[&str]| needles.iter().any(|n| error.contains(n));
    // The Database API v1 has no scoped-key support at all. v3 words a missing
    // permission the same way, but only v1 wraps it in `{"error": …}`.
    if has(&[r#""error":"You are not allowed to perform this action""#]) {
        return Some(
            "BUNNY_API_KEY is a scoped key. `db group`, `db fork`, `db restore`, \
             `db versions` and `db create --group` use bunny's v1 database API, which \
             rejects scoped keys; use the account API key",
        );
    }
    if has(&["You are not allowed to perform this action"]) {
        return Some(
            "BUNNY_API_KEY is a scoped key without the `Database` permission or the database \
             this needs, or one that does not allow this IP address. Listing and creating \
             need access to all databases. `db config`, `db active-usage`, `db group`, \
             `db fork`, `db restore`, `db versions` and `db create --group` work only with \
             the account API key",
        );
    }
    if has(&[
        "scopedApiKey.forbidden",
        "scoped API key does not have permission",
    ]) {
        return Some(
            "BUNNY_API_KEY is a scoped key without the permission or resource this needs, or \
             one that does not allow this IP address. \
             Listing and creating need access to all resources of a type; a key limited \
             to some of them can only `get` those by id. Keys can't be edited: create a \
             new one",
        );
    }
    if is_auth_error(error) {
        return Some(
            "BUNNY_API_KEY is a scoped key. It may be expired, deleted or not allowed from \
             this IP address, or this endpoint may not accept scoped keys; the account API \
             key works everywhere",
        );
    }
    None
}

fn get_env_url(var: &str) -> Option<String> {
    match env::var(var) {
        Ok(url) if !url.is_empty() => Some(url),
        _ => None,
    }
}

/// Read a custom base URL for the bunny.net Core/Compute/Shield API.
pub fn get_api_url() -> Option<String> {
    get_env_url("BUNNY_API_URL")
}

/// Read a custom base URL for the bunny.net Containers API.
pub fn get_containers_url() -> Option<String> {
    get_env_url("BUNNY_CONTAINERS_URL")
}

/// Read a custom base URL for the bunny.net Stream API.
pub fn get_stream_url() -> Option<String> {
    get_env_url("BUNNY_STREAM_URL")
}

/// Read a custom base URL for the bunny.net Storage API.
pub fn get_storage_url() -> Option<String> {
    get_env_url("BUNNY_STORAGE_URL")
}

/// Read a custom base URL for the bunny.net Database API.
pub fn get_database_url() -> Option<String> {
    get_env_url("BUNNY_DATABASE_URL")
}

/// Read a custom base URL for the bunny.net CDN Logging API.
pub fn get_logging_url() -> Option<String> {
    get_env_url("BUNNY_LOGGING_URL")
}

/// Read a custom base URL for the bunny.net Origin Errors API.
pub fn get_origin_errors_url() -> Option<String> {
    get_env_url("BUNNY_ORIGIN_ERRORS_URL")
}

/// Build a `LoggingClient` with optional base URL override.
///
/// Read-only surface, but access-log responses can carry signed URLs —
/// response-body debug output is redacted unless `reveal` is set.
pub fn logging_client_with_reveal(opts: &ClientOpts) -> Result<LoggingClient> {
    let api_key = get_api_key()?;
    let mut client = if let Some(url) = get_logging_url() {
        LoggingClient::with_base_url(api_key, url)
    } else {
        LoggingClient::new(api_key)
    }
    .with_debug(opts.debug)
    .with_debug_reveal_secrets(opts.reveal_secrets)
    .with_dry_run(opts.dry_run);
    if let Some(dir) = get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Build an `OriginErrorsClient` with optional base URL override.
///
/// Read-only surface, but log responses can carry signed URLs —
/// response-body debug output is redacted unless `reveal` is set.
pub fn origin_errors_client_with_reveal(opts: &ClientOpts) -> Result<OriginErrorsClient> {
    let api_key = get_api_key()?;
    let mut client = if let Some(url) = get_origin_errors_url() {
        OriginErrorsClient::with_base_url(api_key, url)
    } else {
        OriginErrorsClient::new(api_key)
    }
    .with_debug(opts.debug)
    .with_debug_reveal_secrets(opts.reveal_secrets)
    .with_dry_run(opts.dry_run);
    if let Some(dir) = get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Build a `DatabaseClient` with optional base URL override and reveal-secrets flag.
pub fn database_client_with_reveal(opts: &ClientOpts) -> Result<DatabaseClient> {
    let api_key = get_api_key()?;
    let mut client = if let Some(url) = get_database_url() {
        DatabaseClient::new(api_key).with_base_url(url)
    } else {
        DatabaseClient::new(api_key)
    }
    .with_debug(opts.debug)
    .with_debug_reveal_secrets(opts.reveal_secrets)
    .with_dry_run(opts.dry_run);
    if let Some(dir) = get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Read the bunny.net Storage Zone access key from the BUNNY_STORAGE_KEY
/// environment variable.
///
/// Returns `Some(key)` if set and non-empty, `None` otherwise.
/// The caller is responsible for falling back to fetching the password
/// from the Core API if `None` is returned.
pub fn get_storage_key() -> Option<String> {
    match env::var("BUNNY_STORAGE_KEY") {
        Ok(key) if !key.is_empty() => Some(key),
        _ => None,
    }
}

/// Build a `CoreClient` with optional base URL override and reveal-secrets flag.
pub fn core_client(opts: &ClientOpts) -> Result<CoreClient> {
    let api_key = get_api_key()?;
    let mut client = if let Some(url) = get_api_url() {
        CoreClient::with_base_url(api_key, url)
    } else {
        CoreClient::new(api_key)
    }
    .with_debug(opts.debug)
    .with_debug_reveal_secrets(opts.reveal_secrets)
    .with_dry_run(opts.dry_run);
    if let Some(dir) = get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Build a `ShieldClient` with optional base URL override and reveal-secrets flag.
pub fn shield_client_with_reveal(opts: &ClientOpts) -> Result<ShieldClient> {
    let api_key = get_api_key()?;
    let mut client = if let Some(url) = get_api_url() {
        ShieldClient::with_base_url(api_key, url)
    } else {
        ShieldClient::new(api_key)
    }
    .with_debug(opts.debug)
    .with_debug_reveal_secrets(opts.reveal_secrets)
    .with_dry_run(opts.dry_run);
    if let Some(dir) = get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Build a `ComputeClient` with optional base URL override and reveal-secrets flag.
pub fn compute_client_with_reveal(opts: &ClientOpts) -> Result<ComputeClient> {
    let api_key = get_api_key()?;
    let mut client = if let Some(url) = get_api_url() {
        ComputeClient::with_base_url(api_key, url)
    } else {
        ComputeClient::new(api_key)
    }
    .with_debug(opts.debug)
    .with_debug_reveal_secrets(opts.reveal_secrets)
    .with_dry_run(opts.dry_run);
    if let Some(dir) = get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Build a `ContainersClient` with optional base URL override and reveal-secrets flag.
pub fn containers_client_with_reveal(opts: &ClientOpts) -> Result<ContainersClient> {
    let api_key = get_api_key()?;
    let mut client = if let Some(url) = get_containers_url() {
        ContainersClient::with_base_url(api_key, url)
    } else {
        ContainersClient::new(api_key)
    }
    .with_debug(opts.debug)
    .with_debug_reveal_secrets(opts.reveal_secrets)
    .with_dry_run(opts.dry_run);
    if let Some(dir) = get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Read the bunny.net Stream API key from the BUNNY_STREAM_KEY environment variable.
///
/// Returns `Some(key)` if set and non-empty, `None` otherwise.
/// The caller is responsible for falling back to fetching the key from the
/// VideoLibrary's `ApiKey` field via the Core API if `None` is returned.
pub fn get_stream_key() -> Option<String> {
    match env::var("BUNNY_STREAM_KEY") {
        Ok(key) if !key.is_empty() => Some(key),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::explain_scoped_key_error as explain;
    use super::{Credential, credential_used};

    #[test]
    fn errors_are_attributed_to_the_credential_that_was_sent() {
        let storage = "Storage API error 401: Unauthorized";
        let stream = "Stream API returned HTTP 401 Unauthorized: ";
        let tus = "TUS create failed (HTTP 401 Unauthorized): ";
        let core = "bunny.net API error 401 (authentication.failed): no";
        for stream_key_set in [true, false] {
            assert_eq!(
                credential_used(storage, stream_key_set),
                Credential::Storage
            );
            assert_eq!(credential_used(tus, stream_key_set), Credential::Stream);
            assert_eq!(credential_used(core, stream_key_set), Credential::Account);
        }
        assert_eq!(credential_used(stream, true), Credential::Stream);
        assert_eq!(credential_used(stream, false), Credential::Account);
    }

    #[test]
    fn forbidden_errors_name_the_missing_permission() {
        for err in [
            "bunny.net API error 403 (scopedApiKey.forbidden): nope",
            "The scoped API key does not have permission to perform this action.",
        ] {
            assert!(explain(err).unwrap().contains("permission or resource"));
        }
    }

    #[test]
    fn database_v1_rejection_is_not_blamed_on_a_permission() {
        let v1 = r#"HTTP 403 Forbidden: {"error":"You are not allowed to perform this action"}"#;
        assert!(explain(v1).unwrap().contains("rejects scoped keys"));
        let v3 = "HTTP 403 Forbidden: You are not allowed to perform this action";
        assert!(explain(v3).unwrap().contains("`Database` permission"));
    }

    #[test]
    fn unauthorized_errors_list_the_possible_causes() {
        for err in [
            "bunny.net API error 401 (authentication.failed): Authentication is required.",
            "Origin Errors API returned HTTP 401 Unauthorized",
            "Shield API returned status 403 Forbidden",
        ] {
            assert!(explain(err).unwrap().contains("expired"), "{err}");
        }
    }

    #[test]
    fn unrelated_errors_get_no_tip() {
        assert!(explain("bunny.net API error 404 (pullzone.not_found): gone").is_none());
        assert!(explain("HTTP request failed: connection refused").is_none());
    }
}
