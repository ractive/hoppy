use std::sync::LazyLock;

use assert_cmd::Command;
use regex::Regex;

/// Shared regex for matching a non-header table data row in CLI table-format output.
///
/// `tabled` separates rows with `|`. The header row contains alphabetic column
/// names (e.g. `| ID | Domain |`); data rows in these tests always begin with
/// a numeric ID or other digit-led cell. Matching `|` + optional whitespace +
/// a digit excludes the header so `data_rows >= 1` means at least one real
/// data row beneath the header.
pub static DATA_ROW_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\|\s*\d").expect("DATA_ROW_RE compiles"));

/// Snapshot helper for CLI text output.
///
/// Applies a normalising filter that strips the platform-specific `.exe`
/// suffix clap renders for `argv[0]` on Windows, so snapshots captured on
/// Unix-likes still match on `*-pc-windows-msvc` runners.
///
/// Use this for any snapshot whose body can contain the binary name
/// (e.g. `--help` output, error messages echoing `Usage: hoppy ...`).
#[macro_export]
macro_rules! assert_cli_snapshot {
    ($value:expr) => {{
        insta::with_settings!({filters => vec![
            (r"\bhoppy\.exe\b", "hoppy"),
        ]}, {
            insta::assert_snapshot!($value);
        });
    }};
}

/// Build a hoppy Command with all BUNNY_* env vars cleared.
pub fn hoppy_cmd() -> Command {
    let mut cmd = Command::cargo_bin("hoppy").expect("binary not found");
    // Never record mock-server responses: a fixture-refresh sweep sets
    // HOPPY_RECORD_DIR on the whole `cargo test` invocation, and offline
    // wiremock tests would otherwise write their mock payloads into the
    // recording directory alongside real live-API responses.
    cmd.env_remove("HOPPY_RECORD_DIR");
    cmd.env_remove("HOPPY_NO_REDACT");
    cmd.env_remove("BUNNY_API_KEY");
    cmd.env_remove("BUNNY_API_URL");
    cmd.env_remove("BUNNY_STORAGE_URL");
    cmd.env_remove("BUNNY_STREAM_URL");
    cmd.env_remove("BUNNY_CONTAINERS_URL");
    cmd.env_remove("BUNNY_DATABASE_URL");
    cmd.env_remove("BUNNY_STORAGE_KEY");
    cmd.env_remove("BUNNY_STREAM_KEY");
    cmd.env_remove("BUNNY_LOGGING_URL");
    cmd.env_remove("BUNNY_ORIGIN_ERRORS_URL");
    cmd
}

/// Build a hoppy Command pointed at a mock server for the core API.
pub fn hoppy_mock_cmd(api_key: &str, core_url: &str) -> Command {
    let mut cmd = hoppy_cmd();
    cmd.env("BUNNY_API_KEY", api_key);
    cmd.env("BUNNY_API_URL", core_url);
    // `pull-zone list` / `count` also look up Magic Containers zones. Point the
    // containers API at the same mock server so tests never reach the network;
    // an unmocked `/apps` answers 404, which hoppy reports as a warning.
    cmd.env("BUNNY_CONTAINERS_URL", core_url);
    // `search` also looks up databases; keep that off the network as well.
    cmd.env("BUNNY_DATABASE_URL", core_url);
    cmd
}

/// Variant that also sets storage/stream/containers URLs.
#[allow(dead_code)]
pub fn hoppy_mock_cmd_full(
    api_key: &str,
    core_url: &str,
    storage_url: Option<&str>,
    stream_url: Option<&str>,
    containers_url: Option<&str>,
) -> Command {
    let mut cmd = hoppy_mock_cmd(api_key, core_url);
    if let Some(url) = storage_url {
        cmd.env("BUNNY_STORAGE_URL", url);
        cmd.env("BUNNY_STORAGE_KEY", "mock-storage-key");
    }
    if let Some(url) = stream_url {
        cmd.env("BUNNY_STREAM_URL", url);
        cmd.env("BUNNY_STREAM_KEY", "mock-stream-key");
    }
    if let Some(url) = containers_url {
        cmd.env("BUNNY_CONTAINERS_URL", url);
    }
    cmd
}

/// Load a fixture file from the shared fixtures/ directory.
///
/// Fixtures live at the workspace root; CARGO_MANIFEST_DIR points to
/// crates/hoppy-cli/, so we go up two levels.
pub fn fixture(relative_path: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("fixtures")
        .join(relative_path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {relative_path}: {e}"))
}

#[cfg(feature = "live-api")]
pub fn hoppy_live_cmd() -> Command {
    // `assert_cmd::Command` inherits the parent env by default, so
    // `HOPPY_RECORD_DIR` (when set on the test invocation) reaches the
    // spawned `hoppy` and the fixture-refresh sweep works out of the box.
    let cmd = Command::cargo_bin("hoppy").expect("binary not found");
    assert!(
        std::env::var("BUNNY_API_KEY").is_ok(),
        "BUNNY_API_KEY required"
    );
    cmd
}

#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub fn unique_name(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{ts}-{n}")
}

// ---------------------------------------------------------------------------
// Live API test helpers
// ---------------------------------------------------------------------------

/// Result of a live hoppy command.
#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub struct LiveResult {
    pub json: Option<serde_json::Value>,
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
}

/// Run `hoppy --format json <args>` against the live API and parse JSON output.
#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub fn hoppy_live_json(args: &[&str]) -> LiveResult {
    let output = hoppy_live_cmd()
        .args(["--format", "json"])
        .args(args)
        .output()
        .expect("failed to run hoppy");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let json = serde_json::from_str(&stdout).ok();
    LiveResult {
        json,
        stdout,
        stderr,
        success: output.status.success(),
    }
}

/// Run `hoppy --format json <args>` against the live API, retrying while a new
/// video library is unknown to the Stream API, with linear backoff (2s, 4s, 6s,
/// 8s), up to 5 attempts total.
///
/// A freshly created video library's per-library `AccessKey` is valid
/// against bunny.net's Core API immediately, but takes ~2-8 seconds to
/// propagate to the Stream API (`video.bunnycdn.com`). Requests against that
/// library's Stream API endpoints made during the propagation window come
/// back as 404 "The requested video library was not found." (seen 2026-12-23)
/// or as a bare `401 Unauthorized` (until then).
/// This is a real (short-lived) eventual-consistency window on bunny.net's
/// side, not a client bug — the resolved Stream client already uses the
/// correct per-library key. See
/// `hoppy-knowledgebase/backlog/live-stream-collection-401.md` and
/// `hoppy-knowledgebase/backlog/live-stream-statistics-401-retry.md`.
///
/// Only use this for calls that hit the Stream API with a per-library key;
/// Core API calls (`api.bunny.net`, account API key) aren't subject to this
/// quirk and should use the plain [`hoppy_live_json`] instead.
#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub fn hoppy_live_json_new_library(args: &[&str]) -> LiveResult {
    const MAX_ATTEMPTS: u32 = 5;
    let not_ready = |r: &LiveResult| {
        !r.success && (r.stderr.contains("401") || r.stderr.contains("video library was not found"))
    };
    let mut result = hoppy_live_json(args);
    let mut attempt = 1;
    while not_ready(&result) && attempt < MAX_ATTEMPTS {
        std::thread::sleep(std::time::Duration::from_secs(u64::from(attempt) * 2));
        result = hoppy_live_json(args);
        attempt += 1;
    }
    result
}

/// Run `hoppy --yes <args>` against the live API (raw, no JSON parsing).
#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub fn hoppy_live_raw(args: &[&str]) -> LiveResult {
    let output = hoppy_live_cmd()
        .arg("--yes")
        .args(args)
        .output()
        .expect("failed to run hoppy");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    LiveResult {
        json: None,
        stdout,
        stderr,
        success: output.status.success(),
    }
}

/// Run `hoppy --yes --format json <args>` against the live API.
#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub fn hoppy_live_json_yes(args: &[&str]) -> LiveResult {
    let output = hoppy_live_cmd()
        .args(["--yes", "--format", "json"])
        .args(args)
        .output()
        .expect("failed to run hoppy");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let json = serde_json::from_str(&stdout).ok();
    LiveResult {
        json,
        stdout,
        stderr,
        success: output.status.success(),
    }
}

/// Cleanup stack — collects delete commands and runs them in reverse order.
/// Uses best-effort: failures are printed but don't propagate.
#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub struct CleanupStack {
    actions: Vec<Vec<String>>,
}

#[cfg(feature = "live-api")]
#[allow(dead_code)]
impl CleanupStack {
    pub fn new() -> Self {
        Self {
            actions: Vec::new(),
        }
    }

    /// Push a cleanup command (args to pass to hoppy --yes).
    pub fn push(&mut self, args: &[&str]) {
        self.actions
            .push(args.iter().map(|s| s.to_string()).collect());
    }

    /// Run all cleanup commands in reverse order (best-effort).
    pub fn run(&self) {
        for args in self.actions.iter().rev() {
            let str_args: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            let result = hoppy_live_raw(&str_args);
            if !result.success {
                eprintln!(
                    "cleanup warning: `hoppy {}` failed: {}",
                    args.join(" "),
                    result.stderr.trim()
                );
            }
        }
    }
}

/// Run a lifecycle test with panic-safe cleanup.
/// The closure receives a mutable `CleanupStack` to register teardown actions.
/// Even if the closure panics, cleanup runs.
#[cfg(feature = "live-api")]
#[allow(dead_code)]
pub fn run_lifecycle<F>(f: F)
where
    F: FnOnce(&mut CleanupStack) + std::panic::UnwindSafe,
{
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let cleanup = AssertUnwindSafe(std::cell::RefCell::new(CleanupStack::new()));
    let result = catch_unwind(|| {
        f(&mut cleanup.borrow_mut());
    });
    cleanup.borrow().run();
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}
