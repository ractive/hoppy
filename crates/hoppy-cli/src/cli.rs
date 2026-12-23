use bunny_net_api::core::types::{
    EdgeScriptExecutionPhase, LogAnonymizationType, OptimizerWatermarkPosition, PermaCacheType,
    PreloadingScreenTheme, PullZoneLogForwarderProtocolType, PullZonePrivateKeyType,
    PullZoneTierType, ShieldDDosProtectionType, StickySessionType,
};
use bunny_net_api::shield::types::{
    AccessListAction, AccessListType, BotCategorizationAction, BotCategoryAction,
    BotDetectionExecutionMode, BotDetectionSensitivity, BrowserFingerprintAggression,
    DdosShieldSensitivity, RateLimitActionType, RateLimitCounterKey, ReviewActionType,
    UploadScanningScannerMode, WafExecutionMode, WafRuleActionType, WafRuleOperatorType,
    WafRuleSeverityType, WafRuleTransformationType,
};
use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use std::ffi::OsString;

/// A resource id accepted either positionally (`get 123`) or with `--id 123`.
///
/// Flatten it into a subcommand (`#[command(flatten)] id: IdArg<i64>`) and read
/// it with [`IdArg::get`]. Supplying both forms is a usage error, and so is
/// supplying neither. Implemented by hand (rather than derived) so that the
/// parsed value is a plain `T`, which keeps `get` infallible.
#[derive(Debug, Clone)]
pub struct IdArg<T>(T);

impl<T> IdArg<T> {
    /// The id the user supplied, via whichever form.
    pub fn get(&self) -> &T {
        &self.0
    }
}

const ID_POSITIONAL: &str = "id_positional";
const ID_FLAG: &str = "id";

impl<T> Args for IdArg<T>
where
    T: std::str::FromStr + Clone + Send + Sync + 'static,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    fn augment_args(cmd: clap::Command) -> clap::Command {
        cmd.arg(
            clap::Arg::new(ID_POSITIONAL)
                .value_name("ID")
                .help("Resource ID (positional form of --id)")
                .value_parser(clap::value_parser!(T))
                .conflicts_with(ID_FLAG)
                .required_unless_present(ID_FLAG),
        )
        .arg(
            clap::Arg::new(ID_FLAG)
                .long("id")
                .value_name("ID")
                .help("Resource ID")
                .value_parser(clap::value_parser!(T)),
        )
    }

    fn augment_args_for_update(cmd: clap::Command) -> clap::Command {
        Self::augment_args(cmd)
    }
}

impl<T> clap::FromArgMatches for IdArg<T>
where
    T: Clone + Send + Sync + 'static,
{
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        matches
            .get_one::<T>(ID_FLAG)
            .or_else(|| matches.get_one::<T>(ID_POSITIONAL))
            .cloned()
            .map(Self)
            .ok_or_else(|| clap::Error::new(ErrorKind::MissingRequiredArgument))
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

/// Build the `-V` / `--version` string from compile-time provenance. clap
/// prepends the binary name when printing, so the user sees e.g.
/// `hoppy 0.3.0 (abc123def456 2026-05-26)`. With SHA + date populated this
/// returns `"0.3.0 (abc123def456 2026-05-26)"`; with both empty
/// (e.g. `CARGO_HOPPY_FORCE_NO_GIT=1`) it returns bare `CARGO_PKG_VERSION`.
pub fn build_version_string() -> String {
    format_version(
        env!("CARGO_PKG_VERSION"),
        env!("HOPPY_BUILD_VERSION_SHA"),
        env!("HOPPY_BUILD_DATE"),
    )
}

/// Parse the CLI, rewriting clap's confusing "unexpected argument '-1'" error
/// (and similar negative-number trip-wires) into a human-readable hint.
///
/// clap parses tokens like `-1`, `-2.5`, or `-12h` as short flags rather than
/// values, so `hoppy container app create --min -1 ...` fails with
/// `error: unexpected argument '-1' found` even though the user obviously
/// meant `--min` to receive `-1`. This wrapper detects that case and emits a
/// message that points at the preceding `--<flag>` and the `--flag=value`
/// workaround.
///
/// A bare `hoppy` is parsed as `hoppy -h` (see `argv_for_bare_invocation`),
/// so it prints the short help and exits 0. Plain `Cli::parse()` would exit 2.
pub fn parse_or_exit() -> Cli {
    match Cli::try_parse_from(argv_for_bare_invocation(std::env::args_os().collect())) {
        Ok(cli) => cli,
        Err(err) => exit_with_friendly_error(err, std::env::args().collect()),
    }
}

/// A bare `hoppy` (no arguments) runs as `hoppy -h`: the short help on
/// stdout and exit 0, instead of clap's usage error (help on stderr, exit 2).
/// winget's validator runs the installed binary without arguments and counts
/// any non-zero exit as a failure. Every other argv is left as it is, so
/// invalid arguments, unknown subcommands and a bare subcommand group
/// (`hoppy dns`) still exit non-zero.
fn argv_for_bare_invocation(mut argv: Vec<OsString>) -> Vec<OsString> {
    if argv.len() <= 1 {
        if argv.is_empty() {
            argv.push(OsString::from("hoppy"));
        }
        argv.push(OsString::from("-h"));
    }
    argv
}

fn exit_with_friendly_error(err: clap::Error, argv: Vec<String>) -> ! {
    if let Some(rendered) = rewrite_negative_value_error(&err, &argv) {
        let mut cmd = Cli::command();
        let new_err = cmd.error(ErrorKind::InvalidValue, rendered);
        new_err.exit()
    } else {
        err.exit()
    }
}

/// Return a friendlier error message when clap rejected a negative-looking
/// value (`-1`, `-2.5`, ...) that almost certainly belongs to the preceding
/// `--<flag>`. Returns `None` if the error is something else.
fn rewrite_negative_value_error(err: &clap::Error, argv: &[String]) -> Option<String> {
    if err.kind() != ErrorKind::UnknownArgument {
        return None;
    }
    let invalid = match err.get(ContextKind::InvalidArg)? {
        ContextValue::String(s) => s.clone(),
        ContextValue::Strings(v) => v.first()?.clone(),
        _ => return None,
    };
    if !looks_like_negative_number(&invalid) {
        return None;
    }
    let preceding_flag = preceding_long_flag(argv, &invalid);
    Some(format_negative_value_hint(
        &invalid,
        preceding_flag.as_deref(),
    ))
}

fn looks_like_negative_number(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'-' {
        return false;
    }
    // Accept `-1`, `-1.5`, `-.5`, `-1e3` etc.; require at least one digit.
    let rest = &s[1..];
    let has_digit = rest.chars().any(|c| c.is_ascii_digit());
    let only_numeric = rest
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-');
    has_digit && only_numeric
}

/// Walk argv and find the long flag (e.g. `--min`) that immediately precedes
/// the offending negative-looking token. Returns the flag name without the
/// leading `--`, or `None` if no such flag is found.
fn preceding_long_flag(argv: &[String], invalid: &str) -> Option<String> {
    let idx = argv.iter().position(|a| a == invalid)?;
    if idx == 0 {
        return None;
    }
    let prev = &argv[idx - 1];
    let stripped = prev.strip_prefix("--")?;
    if stripped.is_empty() || stripped.contains('=') {
        return None;
    }
    Some(stripped.to_string())
}

fn format_negative_value_hint(invalid: &str, preceding: Option<&str>) -> String {
    match preceding {
        Some(flag) => format!(
            "the value '{invalid}' looks like a negative number, but clap parsed it as a flag.\n\n\
             '--{flag}' expected a value. To pass a negative value, use the '=' form:\n    \
             --{flag}={invalid}\n\n\
             If '--{flag}' is a count or ID, negative values are not accepted — pass a non-negative number instead."
        ),
        None => format!(
            "the value '{invalid}' looks like a negative number, but clap parsed it as a flag.\n\n\
             To pass a negative value to a long flag, use the '=' form: --<flag>={invalid}"
        ),
    }
}

fn format_version(pkg: &str, sha: &str, date: &str) -> String {
    if sha.is_empty() {
        pkg.to_owned()
    } else if date.is_empty() {
        format!("{pkg} ({sha})")
    } else {
        format!("{pkg} ({sha} {date})")
    }
}

fn version_str() -> &'static str {
    use std::sync::OnceLock;
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(build_version_string).as_str()
}

#[derive(Parser)]
#[command(
    name = "hoppy",
    version = version_str(),
    about = "CLI for bunny.net services",
    long_about = "A CLI tool for managing bunny.net cloud and edge services.\n\nSet the BUNNY_API_KEY environment variable to authenticate."
)]
pub struct Cli {
    /// Output format
    #[arg(long, value_enum, default_value_t = OutputFormat::Table, global = true)]
    pub format: OutputFormat,

    /// Enable debug output (shows HTTP requests)
    #[arg(long, global = true)]
    pub debug: bool,

    /// Suppress non-essential output. On predicate commands
    /// (`auth check`, `db ping`) the stdout payload is suppressed on
    /// success — the exit code carries the signal. On data commands the
    /// primary payload still prints; only hints/progress bars are hidden.
    #[arg(long, global = true)]
    pub quiet: bool,

    /// Skip confirmation prompts
    #[arg(long, short = 'y', global = true)]
    pub yes: bool,

    /// Preview mutating API calls without sending them; read-only requests
    /// still execute. Implies --yes. A blocked composite command (e.g.
    /// `container app delete --cascade`) previews only the first mutating
    /// request it would have sent, not any follow-up requests.
    #[arg(long, global = true)]
    pub dry_run: bool,

    /// Reveal redacted secrets in output (env values, passwords, tokens).
    /// Off by default for safety; opt in explicitly.
    #[arg(long, global = true)]
    pub reveal: bool,

    /// Reveal a specific env-var by name (case-insensitive). Repeatable.
    /// Useful when you want one variable but not all secrets.
    #[arg(long = "reveal-env", value_name = "KEY", global = true)]
    pub reveal_env: Vec<String>,

    /// Suppress drill-down hints (next-step suggestions) on stderr.
    /// Hints never touch stdout, so piped/JSON payloads stay clean either way.
    #[arg(long, global = true)]
    pub no_hints: bool,

    /// Record API responses as JSON fixtures under `<DIR>/<domain>/` (one
    /// subdirectory per service: core, compute, containers, database,
    /// logging, origin-errors, shield, storage, stream). Writes are
    /// idempotent — unchanged files are left alone. May also be set via
    /// `HOPPY_RECORD_DIR=<DIR>`.
    #[arg(long, value_name = "DIR", global = true)]
    pub record: Option<String>,

    /// Disable PII redaction in `--record` fixtures. Off by default.
    /// The raw output may contain billing balances, emails, payment IDs,
    /// and signed URLs — do not commit it.
    /// May also be set via `HOPPY_NO_REDACT=1`.
    #[arg(long, global = true, env = "HOPPY_NO_REDACT")]
    pub no_redact: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Copy, Clone, ValueEnum)]
pub enum OutputFormat {
    Json,
    Table,
    Text,
}

/// Pull Zone billing/performance tier (`Type` in the bunny.net API).
#[derive(Copy, Clone, ValueEnum)]
pub enum ZoneTier {
    /// `Type=0` — single, optimised global network (default).
    Premium,
    /// `Type=1` — cheaper, optimised for high-traffic static assets.
    Volume,
}

impl From<ZoneTier> for bunny_net_api::core::types::PullZoneType {
    fn from(t: ZoneTier) -> Self {
        match t {
            ZoneTier::Premium => Self::Premium,
            ZoneTier::Volume => Self::Volume,
        }
    }
}

/// Watermark position for the Optimizer (kebab-case names for the CLI).
#[derive(Copy, Clone, ValueEnum)]
pub enum OptimizerWatermarkPositionArg {
    /// Top-left corner (value 0)
    TopLeft,
    /// Top-right corner (value 1)
    TopRight,
    /// Bottom-left corner (value 2)
    BottomLeft,
    /// Bottom-right corner (value 3)
    BottomRight,
    /// Centered (value 4)
    Center,
}

impl From<OptimizerWatermarkPositionArg> for OptimizerWatermarkPosition {
    fn from(a: OptimizerWatermarkPositionArg) -> Self {
        match a {
            OptimizerWatermarkPositionArg::TopLeft => Self::TopLeft,
            OptimizerWatermarkPositionArg::TopRight => Self::TopRight,
            OptimizerWatermarkPositionArg::BottomLeft => Self::BottomLeft,
            OptimizerWatermarkPositionArg::BottomRight => Self::BottomRight,
            OptimizerWatermarkPositionArg::Center => Self::Center,
        }
    }
}

/// Protocol for CDN log forwarding to a remote syslog endpoint.
#[derive(Copy, Clone, ValueEnum)]
pub enum PullZoneLogForwardingProtocolArg {
    /// UDP transport (value 0).
    Udp,
    /// TCP transport (value 1).
    Tcp,
    /// TLS-encrypted TCP (value 2).
    TcpEncrypted,
    /// Datadog HTTP ingestion (value 3).
    Datadog,
}

impl From<PullZoneLogForwardingProtocolArg> for PullZoneLogForwarderProtocolType {
    fn from(a: PullZoneLogForwardingProtocolArg) -> Self {
        match a {
            PullZoneLogForwardingProtocolArg::Udp => Self::Udp,
            PullZoneLogForwardingProtocolArg::Tcp => Self::Tcp,
            PullZoneLogForwardingProtocolArg::TcpEncrypted => Self::TcpEncrypted,
            PullZoneLogForwardingProtocolArg::Datadog => Self::DataDog,
        }
    }
}

/// How the last octet of a logged IP address is anonymised.
#[derive(Copy, Clone, ValueEnum)]
pub enum LogAnonymizationTypeArg {
    /// Replace the last octet with a single digit (value 0).
    OneDigit,
    /// Drop the last octet entirely (value 1).
    Drop,
}

impl From<LogAnonymizationTypeArg> for LogAnonymizationType {
    fn from(a: LogAnonymizationTypeArg) -> Self {
        match a {
            LogAnonymizationTypeArg::OneDigit => Self::OneDigit,
            LogAnonymizationTypeArg::Drop => Self::Drop,
        }
    }
}

/// Perma-Cache mode for a pull zone.
#[derive(Copy, Clone, ValueEnum)]
pub enum PermaCacheTypeArg {
    /// Automatically retain content in the linked storage zone (value 0).
    Automatic,
    /// Only retain content explicitly pushed to the storage zone (value 1).
    Manual,
}

impl From<PermaCacheTypeArg> for PermaCacheType {
    fn from(a: PermaCacheTypeArg) -> Self {
        match a {
            PermaCacheTypeArg::Automatic => Self::Automatic,
            PermaCacheTypeArg::Manual => Self::Manual,
        }
    }
}

/// Sticky session affinity mode for a pull zone.
#[derive(Copy, Clone, ValueEnum)]
pub enum StickySessionTypeArg {
    /// No sticky sessions (value 0).
    None,
    /// Sticky sessions via a cookie (value 1).
    Cookie,
}

impl From<StickySessionTypeArg> for StickySessionType {
    fn from(a: StickySessionTypeArg) -> Self {
        match a {
            StickySessionTypeArg::None => Self::None,
            StickySessionTypeArg::Cookie => Self::Cookie,
        }
    }
}

/// Pull Zone billing / network tier (`Type` in the bunny.net API).
#[derive(Copy, Clone, ValueEnum)]
pub enum PullZoneTierTypeArg {
    /// Standard global network (value 0).
    Standard,
    /// Volume tier for high-traffic static assets (value 1).
    Volume,
}

impl From<PullZoneTierTypeArg> for PullZoneTierType {
    fn from(a: PullZoneTierTypeArg) -> Self {
        match a {
            PullZoneTierTypeArg::Standard => Self::Standard,
            PullZoneTierTypeArg::Volume => Self::Volume,
        }
    }
}

/// Shield DDoS protection mode (`ShieldDDosProtectionType` in the bunny.net API).
#[derive(Copy, Clone, ValueEnum)]
pub enum ShieldDDosProtectionTypeArg {
    /// Monitor suspected DDoS traffic but do not block it (value 0).
    DetectOnly,
    /// Actively block DDoS traffic with standard mitigation (value 1).
    ActiveStandard,
    /// Actively block DDoS traffic with aggressive mitigation (value 2).
    ActiveAggressive,
}

impl From<ShieldDDosProtectionTypeArg> for ShieldDDosProtectionType {
    fn from(a: ShieldDDosProtectionTypeArg) -> Self {
        match a {
            ShieldDDosProtectionTypeArg::DetectOnly => Self::DetectOnly,
            ShieldDDosProtectionTypeArg::ActiveStandard => Self::ActiveStandard,
            ShieldDDosProtectionTypeArg::ActiveAggressive => Self::ActiveAggressive,
        }
    }
}

/// Execution phase for an attached edge script (`EdgeScriptExecutionPhase`).
#[derive(Copy, Clone, ValueEnum)]
pub enum EdgeScriptExecutionPhaseArg {
    /// Default: the script is the origin and runs on cache misses (value 0).
    #[value(alias = "on-request")]
    Cache,
    /// Spec phase `LoadBalancer` (value 1).
    #[value(alias = "on-response")]
    LoadBalancer,
    /// Run the script before the cache lookup, on every request (value 2).
    PreCache,
}

impl From<EdgeScriptExecutionPhaseArg> for EdgeScriptExecutionPhase {
    fn from(a: EdgeScriptExecutionPhaseArg) -> Self {
        match a {
            EdgeScriptExecutionPhaseArg::Cache => Self::Cache,
            EdgeScriptExecutionPhaseArg::LoadBalancer => Self::LoadBalancer,
            EdgeScriptExecutionPhaseArg::PreCache => Self::PreCache,
        }
    }
}

/// Colour theme of the preloading screen (`PreloadingScreenTheme`).
#[derive(Copy, Clone, ValueEnum)]
pub enum PreloadingScreenThemeArg {
    /// Dark preloading screen (value 0).
    Dark,
    /// Light preloading screen (value 1).
    Light,
}

impl From<PreloadingScreenThemeArg> for PreloadingScreenTheme {
    fn from(a: PreloadingScreenThemeArg) -> Self {
        match a {
            PreloadingScreenThemeArg::Dark => Self::Dark,
            PreloadingScreenThemeArg::Light => Self::Light,
        }
    }
}

/// Private-key algorithm for a hostname's SSL certificate
/// (`updatePrivateKeyType`).
#[derive(Copy, Clone, ValueEnum)]
pub enum PullZonePrivateKeyTypeArg {
    /// RSA 2048-bit private key.
    Rsa,
    /// Elliptic-curve private key.
    Ec,
}

impl From<PullZonePrivateKeyTypeArg> for PullZonePrivateKeyType {
    fn from(a: PullZonePrivateKeyTypeArg) -> Self {
        match a {
            PullZonePrivateKeyTypeArg::Rsa => Self::Rsa,
            PullZonePrivateKeyTypeArg::Ec => Self::Ec,
        }
    }
}

/// Edge script type (`ScriptType` in the Compute API).
#[derive(Copy, Clone, ValueEnum)]
pub enum ScriptTypeArg {
    /// DNS-layer script (value 0).
    Dns,
    /// CDN script (value 1).
    Cdn,
    /// Middleware script (value 2).
    Middleware,
}

impl From<ScriptTypeArg> for u8 {
    fn from(a: ScriptTypeArg) -> Self {
        match a {
            ScriptTypeArg::Dns => 0,
            ScriptTypeArg::Cdn => 1,
            ScriptTypeArg::Middleware => 2,
        }
    }
}

/// Storage zone tier (`ZoneTier` in the Core API).
#[derive(Copy, Clone, ValueEnum)]
pub enum StorageZoneTierArg {
    /// Standard tier (value 0).
    Standard,
    /// Edge tier (value 1).
    Edge,
}

impl From<StorageZoneTierArg> for i64 {
    fn from(a: StorageZoneTierArg) -> Self {
        match a {
            StorageZoneTierArg::Standard => 0,
            StorageZoneTierArg::Edge => 1,
        }
    }
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // clap subcommand enums are boxed by clap internals
pub enum Commands {
    /// Manage CDN pull zones
    PullZone {
        #[command(subcommand)]
        action: PullZoneAction,
    },

    /// Manage storage zones
    StorageZone {
        #[command(subcommand)]
        action: StorageZoneAction,
    },

    /// Manage storage files
    Storage {
        #[command(subcommand)]
        action: StorageAction,
    },

    /// Manage DNS zones and records
    Dns {
        #[command(subcommand)]
        action: DnsAction,
    },

    /// Manage video streaming
    Stream {
        #[command(subcommand)]
        action: StreamAction,
    },

    /// Manage security (WAF, DDoS, rate limiting)
    Shield {
        #[command(subcommand)]
        action: ShieldAction,
    },

    /// Manage edge scripts
    Script {
        #[command(subcommand)]
        action: ScriptAction,
    },

    /// Manage magic containers
    Container {
        #[command(subcommand)]
        action: ContainerAction,
    },

    /// Manage Bunny Databases (libSQL)
    Db {
        #[command(subcommand)]
        action: DbAction,
    },

    /// Authenticate and validate API key
    Auth {
        #[command(subcommand)]
        action: AuthAction,
    },

    /// View account-level CDN statistics
    Statistics {
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
        /// Filter by pull zone ID
        #[arg(long)]
        pull_zone: Option<i64>,
        /// Filter by server zone (edge PoP) ID
        #[arg(long)]
        server_zone_id: Option<i64>,
        /// Show hourly granularity
        #[arg(long)]
        hourly: bool,
        /// Include the 3xx/4xx/5xx error charts
        #[arg(long)]
        load_errors: bool,
        /// Include the origin response-time chart
        #[arg(long)]
        load_origin_response_times: bool,
        /// Include the origin-traffic chart
        #[arg(long)]
        load_origin_traffic: bool,
        /// Include the requests-served chart
        #[arg(long)]
        load_requests_served: bool,
        /// Include the bandwidth-used chart
        #[arg(long)]
        load_bandwidth_used: bool,
        /// Include the origin-shield bandwidth chart
        #[arg(long)]
        load_origin_shield_bandwidth: bool,
        /// Include the geographic traffic distribution chart
        #[arg(long)]
        load_geographic_traffic_distribution: bool,
        /// Include the user balance history chart
        #[arg(long)]
        load_user_balance_history: bool,
    },

    /// Retrieve CDN access logs and origin error logs
    Logs {
        #[command(subcommand)]
        action: LogsAction,
    },

    /// Manage video libraries (core API — DRM and transcription stats)
    VideoLibrary {
        #[command(subcommand)]
        action: VideoLibraryAction,
    },

    /// Purge a URL from CDN cache
    Purge {
        /// The URL to purge
        #[arg(long)]
        url: String,
        /// Purge only the exact URL rather than treating it as a directory prefix
        #[arg(long)]
        exact_path: bool,
        /// Return immediately without waiting for the purge to propagate
        #[arg(long = "async")]
        is_async: bool,
    },

    /// Manage account API keys
    Apikey {
        #[command(subcommand)]
        action: ApikeyAction,
    },

    /// View billing summary, payment requests, and download invoices
    Billing {
        #[command(subcommand)]
        action: BillingAction,
    },

    /// List core CDN edge regions and their pricing
    Region {
        #[command(subcommand)]
        action: RegionAction,
    },

    /// List countries recognised by bunny.net (valid ISO codes)
    Country {
        #[command(subcommand)]
        action: CountryAction,
    },

    /// Global cross-resource search
    ///
    /// `GET /search` only indexes DNS, pull and storage zones by name. By default
    /// hoppy also matches container app names and database names (case-insensitive
    /// substring) and adds the pull zones of matched apps. In JSON these extras
    /// are appended as an `ExtraResults` array next to the unchanged `/search`
    /// envelope (omitted when empty); `Id` is a string for `container` and `db`.
    /// Extras are only added on the first page (no `--from`). Use `--server-only`
    /// for the plain `/search` response.
    Search {
        /// The text to search for across pull zones, storage zones, DNS zones,
        /// container apps, databases, etc.
        query: String,
        /// Only query the server-side `/search` (skip container app and database lookups)
        #[arg(long)]
        server_only: bool,
        /// Result offset (skip this many matches)
        #[arg(long)]
        from: Option<i32>,
        /// Maximum number of results to return
        #[arg(long)]
        size: Option<i32>,
    },

    /// Inspect the account audit log
    User {
        #[command(subcommand)]
        action: UserAction,
    },

    /// Generate shell completions
    Completions {
        /// Shell to generate completions for
        #[arg(value_enum)]
        shell: Shell,
    },
}

// -- Auth --

#[derive(Subcommand)]
pub enum AuthAction {
    /// Validate the API key and display account billing info.
    ///
    /// Works with scoped API keys too. Without the Billing.Read permission it
    /// only reports that bunny.net recognises the key: a key that is blocked
    /// from this IP address looks the same.
    Check,
}

// -- Apikey --

#[derive(Subcommand)]
pub enum ApikeyAction {
    /// List the account's API keys.
    ///
    /// Key values are redacted by default; pass `--reveal` to show them.
    List {
        /// Page number (1-based)
        #[arg(long)]
        page: Option<u32>,
        /// Items per page
        #[arg(long)]
        per_page: Option<u32>,
        /// Show full key values instead of redacting them.
        #[arg(long)]
        reveal: bool,
    },
    /// Manage scoped API keys (limited permissions, resources, IPs, expiry).
    ///
    /// These commands need the account API key in BUNNY_API_KEY, or a scoped
    /// key created with `--global-allow`.
    Scoped {
        #[command(subcommand)]
        action: ScopedKeyAction,
    },
}

#[derive(Subcommand)]
pub enum ScopedKeyAction {
    /// List scoped API keys. Never shows the keys themselves.
    List {
        /// Page number (1-based)
        #[arg(long)]
        page: Option<u32>,
        /// Items per page (5-1000)
        #[arg(long)]
        per_page: Option<u32>,
    },
    /// Show a scoped API key's permissions, resources, allowed IPs and expiry
    Get {
        /// Scoped API key ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// List the permissions and resource types a key can be given
    Permissions,
    /// Create a scoped API key and print it. The key is shown only once.
    ///
    /// EXAMPLES:
    ///   # CI key that can only purge one pull zone
    ///   hoppy apikey scoped create --name purge-from-ci --expiry 2027-03-31 \
    ///     --permission PullZone.Purge --resource pullzone=12345
    ///
    ///   # Read-only key for all pull zones and DNS zones, from one network
    ///   hoppy apikey scoped create --name monitoring --expiry 2027-12-31 \
    ///     --permission PullZone.Read,DnsZone.Read \
    ///     --resource pullzone=all --resource dnszone=all --valid-ip 203.0.113.0/24
    #[command(group(clap::ArgGroup::new("lifetime").required(true).args(["expiry", "no_expiry"])))]
    #[command(group(clap::ArgGroup::new("grant").required(true).args(["permissions", "global_allow"])))]
    Create {
        /// Key name, unique on the account
        #[arg(long)]
        name: String,
        /// Description of what the key is for
        #[arg(long)]
        description: Option<String>,
        /// Permission to grant, e.g. PullZone.Read (comma-separated or repeated).
        /// Some need `<type>=all`, see `apikey scoped permissions`
        #[arg(long = "permission", value_name = "PERMISSION", value_delimiter = ',')]
        permissions: Vec<String>,
        /// Resources the key can reach: `<type>=<id>[,<id>…]` or `<type>=all` (repeatable)
        #[arg(long = "resource", value_name = "TYPE=IDS", requires = "permissions")]
        resources: Vec<ResourceScope>,
        /// Grant everything, like the account API key
        #[arg(long, conflicts_with_all = ["permissions", "resources"])]
        global_allow: bool,
        /// IP address or CIDR block allowed to use the key (comma-separated or repeated); any if omitted
        #[arg(long = "valid-ip", value_name = "IP", value_delimiter = ',')]
        valid_ips: Vec<String>,
        /// Expiry in UTC (YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ)
        #[arg(long)]
        expiry: Option<String>,
        /// Create a key that never expires
        #[arg(long)]
        no_expiry: bool,
    },
    /// Create a new key from an existing one and print it. The source key keeps working.
    ///
    /// Every setting you leave out is taken from the source key. Scoped keys
    /// cannot be edited, so this is also how to change one: copy, then delete.
    /// The copy of a full-access key (`--global-allow`) has full access too, unless
    /// you restrict it with `--permission` and `--resource`.
    Copy {
        /// ID of the key to copy (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Name for the new key, unique on the account
        #[arg(long)]
        name: String,
        /// Description of what the key is for
        #[arg(long)]
        description: Option<String>,
        /// Replace the permissions (comma-separated or repeated)
        #[arg(long = "permission", value_name = "PERMISSION", value_delimiter = ',')]
        permissions: Vec<String>,
        /// Replace one resource type's entry: `<type>=<id>[,<id>…]` or `<type>=all` (repeatable)
        #[arg(long = "resource", value_name = "TYPE=IDS")]
        resources: Vec<ResourceScope>,
        /// Replace the allowed IP addresses or CIDR blocks (comma-separated or repeated)
        #[arg(long = "valid-ip", value_name = "IP", value_delimiter = ',')]
        valid_ips: Vec<String>,
        /// Replace the expiry, in UTC (YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ)
        #[arg(long)]
        expiry: Option<String>,
    },
    /// Delete (revoke) a scoped API key. Anything using it stops working.
    Delete {
        /// Scoped API key ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
}

/// A `--resource <type>=<ids>` value for a scoped API key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceScope {
    /// Lowercased resource type, e.g. `pullzone`.
    pub kind: String,
    /// Resource ids, or a single `*` for all of them.
    pub ids: Vec<String>,
}

impl std::str::FromStr for ResourceScope {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let usage = "expected <type>=<id>[,<id>…] or <type>=all, e.g. pullzone=12345";
        let (kind, ids) = s.split_once('=').ok_or(usage)?;
        let kind = kind.trim().to_lowercase();
        // An empty list would be sent as "deny this type", which is never what
        // a typo such as `pullzone=` means.
        let ids: Vec<String> = ids
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| {
                if id.eq_ignore_ascii_case("all") {
                    "*"
                } else {
                    id
                }
            })
            .map(str::to_owned)
            .collect();
        if kind.is_empty() || ids.is_empty() {
            return Err(usage.to_owned());
        }
        if ids.len() > 1 && ids.iter().any(|id| id == "*") {
            return Err("`all` cannot be combined with specific ids".to_owned());
        }
        Ok(Self { kind, ids })
    }
}

// -- Billing --

#[derive(Subcommand)]
pub enum BillingAction {
    /// Show the per-pull-zone billing summary for the current month
    Summary,
    /// List individual billing records (invoices, top-ups, refunds, …)
    ///
    /// Each record's ID can be passed to `billing invoice-pdf --record-id`
    /// or `billing receipt-pdf --record-id`. `Payer` is redacted by default;
    /// pass `--reveal` (or the global `--reveal` flag) to show it.
    Records {
        /// Show the raw payer value instead of redacting it.
        #[arg(long)]
        reveal: bool,
    },
    /// List payment requests (open and settled)
    PaymentRequests,
    /// Download a billing-record invoice as a PDF (streamed to a file)
    ///
    /// Backed by `GET /billing/summary/{id}/pdf`. Returns 404 for record
    /// types that have no formal invoice (e.g. top-ups) — use
    /// `billing receipt-pdf` for those instead.
    InvoicePdf {
        /// Billing record ID (from `billing records` / `billing summary`)
        #[arg(long)]
        record_id: i64,
        /// Path to write the PDF to
        #[arg(long)]
        output: String,
    },
    /// Download a billing record's receipt/document via its pre-signed URL
    /// (streamed to a file)
    ///
    /// Works for every record type that has a document, including top-ups
    /// (record type 2), for which `billing invoice-pdf` 404s.
    ReceiptPdf {
        /// Billing record ID (from `billing records`)
        #[arg(long)]
        record_id: i64,
        /// Path to write the PDF to
        #[arg(long)]
        output: String,
    },
    /// Download a payment-request invoice as a PDF (streamed to a file)
    PaymentRequestPdf {
        /// Payment request ID (from `billing payment-requests`) (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Path to write the PDF to
        #[arg(long)]
        output: String,
    },
}

// -- Region --

#[derive(Subcommand)]
pub enum RegionAction {
    /// List core CDN edge regions and their per-gigabyte pricing
    List,
}

// -- Country --

#[derive(Subcommand)]
pub enum CountryAction {
    /// List countries recognised by bunny.net, with ISO codes and tax info
    List,
}

// -- User (audit log) --

/// Sort order for the audit log.
#[derive(Copy, Clone, ValueEnum)]
pub enum AuditOrderArg {
    /// Oldest entries first.
    Ascending,
    /// Newest entries first.
    Descending,
}

impl From<AuditOrderArg> for bunny_net_api::core::types::AuditLogOrder {
    fn from(a: AuditOrderArg) -> Self {
        match a {
            AuditOrderArg::Ascending => Self::Ascending,
            AuditOrderArg::Descending => Self::Descending,
        }
    }
}

#[derive(Subcommand)]
pub enum UserAction {
    /// Fetch the account audit log for a given date.
    ///
    /// EXAMPLES:
    ///   # All audit entries for one day
    ///   hoppy user audit --date 2026-07-01
    ///
    ///   # Only pull-zone deletions, newest first
    ///   hoppy user audit --date 2026-07-01 --resource-type PullZone --order descending
    Audit {
        /// Date to query (ISO 8601, e.g. 2026-07-01).
        #[arg(long)]
        date: String,
        /// Filter by product area (repeatable).
        #[arg(long)]
        product: Vec<String>,
        /// Filter by resource type (repeatable).
        #[arg(long)]
        resource_type: Vec<String>,
        /// Filter by resource ID (repeatable).
        #[arg(long)]
        resource_id: Vec<String>,
        /// Filter by actor ID (repeatable).
        #[arg(long)]
        actor_id: Vec<String>,
        /// Sort order: ascending or descending.
        #[arg(long, value_enum)]
        order: Option<AuditOrderArg>,
        /// Continuation token from a previous page.
        #[arg(long)]
        continuation_token: Option<String>,
        /// Maximum entries to return.
        #[arg(long)]
        limit: Option<i32>,
    },
}

// -- Logs --

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // PullZone carries many Option<T> filters; clap boxes internally
pub enum LogsAction {
    /// Retrieve CDN access logs for a pull zone.
    ///
    /// Uses the v2 structured JSON endpoint by default (rich filters +
    /// pagination). Pass --legacy to stream the v1 raw pipe-delimited log for a
    /// single date instead. Logs are retained for up to 3 days.
    ///
    /// EXAMPLES:
    ///   # Last 24h of 5xx responses (v2, up to 50 rows)
    ///   hoppy logs pull-zone --id 12345 --status 5xx --limit 50
    ///
    ///   # v2 with an explicit UTC window and country filter
    ///   hoppy logs pull-zone --id 12345 \
    ///     --from 2026-07-08T00:00:00Z --to 2026-07-09T00:00:00Z --country EE
    ///
    ///   # Legacy v1 raw log for one date, streamed to a file
    ///   hoppy logs pull-zone --id 12345 --legacy --date 07-08-26 --output logs.txt
    PullZone {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,

        // ── v2 time range ────────────────────────────────────────────────────
        /// Inclusive start of the time range (UTC, RFC 3339). Defaults to `to - 24h`.
        #[arg(long, value_name = "RFC3339", help_heading = "v2 filters")]
        from: Option<String>,
        /// Exclusive end of the time range (UTC, RFC 3339). Defaults to now.
        #[arg(long, value_name = "RFC3339", help_heading = "v2 filters")]
        to: Option<String>,

        // ── v2 filters ───────────────────────────────────────────────────────
        /// Status filter. v2: comma-separated exact codes (`404`) or classes
        /// (`5xx`). Legacy (--legacy): a single exact status code.
        #[arg(long, value_name = "STATUS", help_heading = "v2 filters")]
        status: Option<String>,
        /// Comma-separated cache statuses to match exactly (e.g. `HIT,MISS,EXPIRED`).
        #[arg(long, value_name = "STATUS", help_heading = "v2 filters")]
        cache_status: Option<String>,
        /// ISO 3166 alpha-2 country code(s), comma-separated (e.g. `EE,DE`).
        #[arg(long, value_name = "CODE", help_heading = "v2 filters")]
        country: Option<String>,
        /// Edge location / server zone (exact match).
        #[arg(long, value_name = "LOCATION", help_heading = "v2 filters")]
        edge_location: Option<String>,
        /// Client IP address filter (IPv4 or IPv6).
        #[arg(long, value_name = "IP", help_heading = "v2 filters")]
        remote_ip: Option<String>,
        /// Case-insensitive substring match against the request URL.
        #[arg(long, value_name = "TEXT", help_heading = "v2 filters")]
        url_contains: Option<String>,
        /// Case-insensitive substring match against the User-Agent header.
        #[arg(long, value_name = "TEXT", help_heading = "v2 filters")]
        user_agent_contains: Option<String>,
        /// Case-insensitive substring match against the Referer header.
        #[arg(long, value_name = "TEXT", help_heading = "v2 filters")]
        referer_contains: Option<String>,
        /// Free-text search. v2: case-insensitive token search across several
        /// columns. Legacy (--legacy): substring search on the raw log line.
        #[arg(long, value_name = "TEXT", help_heading = "v2 filters")]
        search: Option<String>,
        /// Exact request ID (UUID) to look up a single log entry.
        #[arg(long, value_name = "UUID", help_heading = "v2 filters")]
        request_id: Option<String>,
        /// Include origin-shield (edge → shield) requests. Defaults to false.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "v2 filters")]
        include_origin_shield: Option<bool>,

        // ── v2 pagination ────────────────────────────────────────────────────
        /// Maximum entries to return (default 100, capped at 10000).
        #[arg(long, value_name = "N", help_heading = "v2 pagination")]
        limit: Option<i32>,
        /// Number of entries to skip (default 0).
        #[arg(long, value_name = "N", help_heading = "v2 pagination")]
        offset: Option<i64>,
        /// Sort order by timestamp: `asc` or `desc` (default).
        #[arg(long, value_name = "ORDER", help_heading = "v2 pagination")]
        order: Option<String>,

        // ── v1 legacy ────────────────────────────────────────────────────────
        /// Use the legacy v1 raw-log endpoint instead of v2. Requires --date and
        /// streams raw pipe-delimited text (honours --output).
        #[arg(long, help_heading = "v1 legacy")]
        legacy: bool,
        /// Log date for the legacy endpoint (as the API expects, e.g. `07-08-26`).
        /// Required with --legacy.
        #[arg(
            long,
            value_name = "DATE",
            requires = "legacy",
            help_heading = "v1 legacy"
        )]
        date: Option<String>,
        /// Unix millisecond timestamp — inclusive start of the legacy range.
        #[arg(
            long,
            value_name = "MS",
            requires = "legacy",
            help_heading = "v1 legacy"
        )]
        start: Option<i64>,
        /// Unix millisecond timestamp — exclusive end of the legacy range.
        #[arg(
            long,
            value_name = "MS",
            requires = "legacy",
            help_heading = "v1 legacy"
        )]
        end: Option<i64>,
        /// Sort order for the legacy log (`asc` or `desc`).
        #[arg(
            long = "legacy-sort",
            value_name = "ORDER",
            requires = "legacy",
            help_heading = "v1 legacy"
        )]
        legacy_sort: Option<String>,
        /// Request the legacy log as a downloadable attachment.
        #[arg(
            long = "legacy-download",
            requires = "legacy",
            help_heading = "v1 legacy"
        )]
        legacy_download: bool,

        /// Write log output to a file instead of stdout (streamed for --legacy).
        #[arg(long, value_name = "FILE")]
        output: Option<String>,
    },

    /// Retrieve CDN origin error logs for a pull zone on a given date.
    ///
    /// EXAMPLES:
    ///   # Origin errors for one day
    ///   hoppy logs origin-errors --id 12345 --date 10-29-2025
    OriginErrors {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Log date, formatted MM-DD-YYYY (e.g. 10-29-2025).
        #[arg(long, value_name = "MM-DD-YYYY")]
        date: String,
    },
}

// -- Video Library (core API — DRM and transcription stats) --

#[derive(Subcommand)]
pub enum VideoLibraryAction {
    /// Get DRM statistics for a video library
    DrmStatistics {
        /// Video library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
    },
    /// Get transcribing statistics for a video library
    TranscribingStatistics {
        /// Video library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
    },
}

// -- Pull Zone --

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // Update has many Option<T> flags; clap handles boxing
pub enum PullZoneAction {
    /// List all pull zones
    List {
        /// Filter by name
        #[arg(long)]
        search: Option<String>,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<u32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
        /// Do not add the pull zones owned by Magic Containers apps.
        ///
        /// `GET /pullzone` never returns those zones, so by default they are
        /// looked up via the container apps' endpoints and shown on the last
        /// page (marked in an `App` column / `ContainerApp` JSON member).
        #[arg(long)]
        no_container_zones: bool,
    },
    /// Get a specific pull zone
    Get {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Count the total number of pull zones on the account.
    ///
    /// Includes the pull zones owned by Magic Containers apps, which the
    /// bunny.net count endpoint omits.
    Count {
        /// Report the bunny.net count as-is, without Magic Containers zones.
        #[arg(long)]
        no_container_zones: bool,
    },
    /// Check whether a pull zone name is available before creating it.
    Check {
        /// Pull zone name to check
        #[arg(long)]
        name: String,
    },
    /// Create a new pull zone.
    ///
    /// Exactly one of --origin-url or --storage-zone-id must be supplied.
    /// Storage-Zone-backed Pull Zones are the most common static-files
    /// setup; HTTP/HTTPS origins use --origin-url.
    #[command(group = clap::ArgGroup::new("origin")
        .required(true)
        .args(["origin_url", "storage_zone_id"]))]
    #[command(after_help = "EXAMPLES:
  # CDN in front of a public HTTP origin
  hoppy pull-zone create --name my-zone --origin-url https://origin.example.com

  # CDN in front of a Storage Zone (use storage-zone create first)
  hoppy pull-zone create --name my-zone --storage-zone-id 1234

  # After creation, attach a custom hostname and load a free Let's Encrypt cert
  hoppy pull-zone hostname add <pz-id> --hostname cdn.example.com
  hoppy pull-zone hostname load-free-cert --hostname cdn.example.com")]
    Create {
        /// Pull Zone name. Becomes the hostname `<name>.b-cdn.net` and must be globally unique across bunny.net. Lowercase letters, digits, and hyphens only.
        #[arg(long)]
        name: String,
        /// HTTP/HTTPS origin URL the Pull Zone fetches from. Mutually
        /// exclusive with --storage-zone-id.
        #[arg(long, group = "origin")]
        origin_url: Option<String>,
        /// Numeric Storage Zone ID to bind this Pull Zone to. Use
        /// `hoppy storage-zone list` to find IDs. Mutually exclusive with
        /// --origin-url.
        #[arg(long, group = "origin")]
        storage_zone_id: Option<i64>,
        /// Pull Zone billing/performance tier:
        /// `premium` (default — single, optimised network) or
        /// `volume` (cheaper, optimised for high-traffic static assets).
        #[arg(long, value_enum, default_value_t = ZoneTier::Premium)]
        zone_tier: ZoneTier,
    },
    /// Update a pull zone
    #[command(after_help = "EXAMPLES:
  # Enable Optimizer with WebP, CSS/JS minify, and image quality 80
  hoppy pull-zone update <id> --optimizer-enabled true --optimizer-webp true \\
    --optimizer-minify-css true --optimizer-minify-js true --optimizer-image-quality 80

  # After enabling, read Optimizer usage stats
  hoppy pull-zone statistics <id> --type optimizer")]
    Update {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// HTTP/HTTPS origin URL. Mutually exclusive with --storage-zone-id.
        #[arg(long, conflicts_with = "storage_zone_id")]
        origin_url: Option<String>,
        /// Re-bind the Pull Zone to a different Storage Zone. Mutually
        /// exclusive with --origin-url.
        #[arg(long)]
        storage_zone_id: Option<i64>,
        /// Monthly bandwidth limit in bytes (0 = unlimited).
        #[arg(long)]
        monthly_bandwidth_limit: Option<i64>,
        /// Default cache TTL in seconds (-1 = honour origin headers).
        #[arg(long)]
        cache_expiration_time: Option<i64>,
        /// Enable Zone Security (token-signed URLs).
        #[arg(long)]
        zone_security_enabled: Option<bool>,
        /// Serve from US PoPs.
        #[arg(long)]
        enable_geo_zone_us: Option<bool>,
        /// Serve from EU PoPs.
        #[arg(long)]
        enable_geo_zone_eu: Option<bool>,
        /// Serve from Asia PoPs.
        #[arg(long)]
        enable_geo_zone_asia: Option<bool>,
        /// Serve from South America PoPs.
        #[arg(long)]
        enable_geo_zone_sa: Option<bool>,
        /// Serve from Africa PoPs.
        #[arg(long)]
        enable_geo_zone_af: Option<bool>,

        // ── Log forwarding ───────────────────────────────────────────────────
        /// Enable or disable CDN log forwarding to a remote syslog endpoint.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Log forwarding")]
        log_forwarding_enabled: Option<bool>,
        /// Syslog endpoint hostname.
        #[arg(long, value_name = "HOST", help_heading = "Log forwarding")]
        log_forwarding_hostname: Option<String>,
        /// Syslog endpoint port (1–65535).
        #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..), help_heading = "Log forwarding")]
        log_forwarding_port: Option<u16>,
        /// Authentication token for the syslog endpoint. Treated as a secret —
        /// redacted in JSON output unless `--reveal` is set.
        #[arg(long, value_name = "TOKEN", help_heading = "Log forwarding")]
        log_forwarding_token: Option<String>,
        /// Transport protocol: udp, tcp, tcp-encrypted, datadog.
        #[arg(long, value_name = "PROTO", help_heading = "Log forwarding")]
        log_forwarding_protocol: Option<PullZoneLogForwardingProtocolArg>,
        /// Save permanent CDN logs to a storage zone (set --logging-storage-zone-id).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Log forwarding")]
        logging_save_to_storage: Option<bool>,
        /// Storage zone ID that receives permanent logs.
        #[arg(long, value_name = "ID", help_heading = "Log forwarding")]
        logging_storage_zone_id: Option<i64>,

        // ── Optimizer ────────────────────────────────────────────────────────
        /// Enable or disable the Bunny Optimizer for this Pull Zone.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_enabled: Option<bool>,
        /// Let Optimizer auto-select settings based on content type.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_automatic_optimization: Option<bool>,
        /// Maximum image width (px) served to desktop visitors.
        #[arg(long, value_name = "PX", help_heading = "Optimizer")]
        optimizer_desktop_max_width: Option<i32>,
        /// Maximum image width (px) served to mobile visitors.
        #[arg(long, value_name = "PX", help_heading = "Optimizer")]
        optimizer_mobile_max_width: Option<i32>,
        /// JPEG/WebP quality (0–100) for desktop images.
        #[arg(long, value_name = "0-100", help_heading = "Optimizer")]
        optimizer_image_quality: Option<i32>,
        /// JPEG/WebP quality (0–100) for mobile images.
        #[arg(long, value_name = "0-100", help_heading = "Optimizer")]
        optimizer_mobile_image_quality: Option<i32>,
        /// Convert images to WebP when the browser supports it.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_webp: Option<bool>,
        /// Upscale images smaller than the max-width to fill the requested size.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_upscaling: Option<bool>,
        /// Minify CSS files on the fly.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_minify_css: Option<bool>,
        /// Minify JavaScript files on the fly.
        /// Serialises to `OptimizerMinifyJavaScript` on the wire.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_minify_js: Option<bool>,
        /// Enable the image manipulation engine (resize, crop, etc. via URL params).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_manipulation_engine: Option<bool>,
        /// JSON map of named class definitions (class-name → URL params).
        /// See https://docs.bunny.net/docs/optimizer-classes for format.
        /// Example: `'{"thumb":"width=200,quality=80"}'`
        #[arg(long, value_name = "JSON", help_heading = "Optimizer")]
        optimizer_classes: Option<String>,
        /// Force the use of classes defined in --optimizer-classes.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_force_classes: Option<bool>,
        /// Enable watermark overlay on images.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_watermark: Option<bool>,
        /// URL of the watermark image.
        #[arg(long, value_name = "URL", help_heading = "Optimizer")]
        optimizer_watermark_url: Option<String>,
        /// Position of the watermark: top-left, top-right, bottom-left, bottom-right, center.
        #[arg(long, value_name = "POS", help_heading = "Optimizer")]
        optimizer_watermark_position: Option<OptimizerWatermarkPositionArg>,
        /// Watermark offset from the edge as a percentage (0.0–100.0).
        #[arg(long, value_name = "PCT", help_heading = "Optimizer")]
        optimizer_watermark_offset: Option<f64>,
        /// Minimum image size (px) required for a watermark to be applied.
        #[arg(long, value_name = "PX", help_heading = "Optimizer")]
        optimizer_watermark_min_image_size: Option<i32>,
        /// Enable Optimizer Static HTML (WordPress caching).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_static_html: Option<bool>,
        /// WordPress installation path used by Static HTML caching.
        #[arg(long, value_name = "PATH", help_heading = "Optimizer")]
        optimizer_static_html_wp_path: Option<String>,
        /// Cookie name that bypasses Static HTML caching for logged-in users.
        #[arg(long, value_name = "NAME", help_heading = "Optimizer")]
        optimizer_static_html_wp_bypass_cookie: Option<String>,
        /// Pre-render HTML for crawlers (may increase origin load).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_prerender_html: Option<bool>,
        /// Route Optimizer traffic through a dedicated tunnel for origin privacy.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        optimizer_tunnel: Option<bool>,

        // ── Security / compliance (iter-44) ──────────────────────────────────
        /// Allow TLS 1.0 to the CDN edge. Disable for PCI/SOC2 compliance.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        enable_tls1: Option<bool>,
        /// Allow TLS 1.1 to the CDN edge. Disable for PCI/SOC2 compliance.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        enable_tls1_1: Option<bool>,
        /// Automatically provision an SSL certificate for custom hostnames.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        enable_auto_ssl: Option<bool>,
        /// Disable Let's Encrypt provisioning (use only your own uploaded certs).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        disable_lets_encrypt: Option<bool>,
        /// Verify the origin's SSL certificate before serving cached content.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        verify_origin_ssl: Option<bool>,
        /// Send an `Access-Control-Allow-Origin` (CORS) header on responses.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        enable_access_control_origin_header: Option<bool>,
        /// Comma-separated file extensions that receive the CORS header
        /// (e.g. `woff,woff2,ttf`). Pass an empty string to clear.
        #[arg(
            long,
            value_name = "EXTS",
            value_delimiter = ',',
            help_heading = "Security / compliance"
        )]
        access_control_origin_header_extensions: Option<Vec<String>>,
        /// Include a hash of the client's remote IP in the Zone Security
        /// token, binding signed URLs to a single IP.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        zone_security_include_hash_remote_ip: Option<bool>,
        /// Sign every origin request with AWS Signature V4 (required for
        /// private S3-compatible origins).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        aws_signing_enabled: Option<bool>,
        /// AWS Access Key ID for SigV4 origin signing.
        /// WARNING: passed on the command line appears in shell history;
        /// prefer an env var or a wrapper script.
        #[arg(long, value_name = "KEY", help_heading = "Security / compliance")]
        aws_signing_key: Option<String>,
        /// AWS Secret Access Key for SigV4 origin signing.
        /// WARNING: passed on the command line appears in shell history;
        /// prefer an env var or a wrapper script.
        #[arg(long, value_name = "SECRET", help_heading = "Security / compliance")]
        aws_signing_secret: Option<String>,
        /// AWS region name for SigV4 origin signing (e.g. `us-east-1`).
        #[arg(long, value_name = "REGION", help_heading = "Security / compliance")]
        aws_signing_region_name: Option<String>,
        /// Anonymise client IPs in CDN logs (GDPR-friendly).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Security / compliance")]
        logging_ip_anonymization_enabled: Option<bool>,
        /// How the last IP octet is anonymised: `one-digit` or `drop`.
        #[arg(long, value_name = "TYPE", help_heading = "Security / compliance")]
        log_anonymization_type: Option<LogAnonymizationTypeArg>,

        // ── Vary headers (iter-45) ───────────────────────────────────────────
        /// Vary cache entries by client WebP support (serve WebP variants when available).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Vary headers")]
        enable_webp_vary: Option<bool>,
        /// Vary cache entries by client AVIF support (serve AVIF variants when available).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Vary headers")]
        enable_avif_vary: Option<bool>,
        /// Vary cache entries by the `Cookie` request header (combine with
        /// `--cookie-vary-parameters` to scope to specific cookies).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Vary headers")]
        enable_cookie_vary: Option<bool>,
        /// Vary cache entries by the client's country code (GeoIP).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Vary headers")]
        enable_country_code_vary: Option<bool>,
        /// Vary cache entries by the client's country + state/region code.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Vary headers")]
        enable_country_state_code_vary: Option<bool>,
        /// Vary cache entries by the requested `Host` header.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Vary headers")]
        enable_hostname_vary: Option<bool>,
        /// Vary cache entries by mobile vs desktop user-agent detection.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Vary headers")]
        enable_mobile_vary: Option<bool>,

        // ── Performance / caching (iter-45) ──────────────────────────────────
        /// Enable Cache Slice — serve large files in parallel range slices.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        enable_cache_slice: Option<bool>,
        /// Enable Smart Cache — bunny.net heuristics override cache headers.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        enable_smart_cache: Option<bool>,
        /// Enable Safe Hop — retry failed origin requests via a healthy region.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        enable_safe_hop: Option<bool>,
        /// Strip query strings from the cache key (cache as if no query string).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        ignore_query_strings: Option<bool>,
        /// Sort query string parameters before computing the cache key,
        /// so `?a=1&b=2` and `?b=2&a=1` share one cache entry.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        enable_query_string_ordering: Option<bool>,
        /// Comma-separated query string parameters to include in the cache
        /// key (e.g. `v,locale`). Pass an empty string to clear.
        #[arg(
            long,
            value_name = "PARAMS",
            value_delimiter = ',',
            help_heading = "Performance / caching"
        )]
        query_string_vary_parameters: Option<Vec<String>>,
        /// Comma-separated cookies to include in the cache key
        /// (e.g. `session,locale`). Pass an empty string to clear.
        #[arg(
            long,
            value_name = "COOKIES",
            value_delimiter = ',',
            help_heading = "Performance / caching"
        )]
        cookie_vary_parameters: Option<Vec<String>>,
        /// Serve stale content while a fresh copy is fetched in the background.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        use_stale_while_updating: Option<bool>,
        /// Serve stale content if the origin is unreachable.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        use_stale_while_offline: Option<bool>,
        /// Refresh cache entries in the background before they expire.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        use_background_update: Option<bool>,
        /// Override `Cache-Control` max-age (seconds) for edge caching. 0 = disable override.
        #[arg(
            long,
            value_name = "SECONDS",
            value_parser = clap::value_parser!(i64).range(0..),
            help_heading = "Performance / caching"
        )]
        cache_control_max_age_override: Option<i64>,
        /// Override `Cache-Control: public` max-age (seconds). 0 = disable override.
        #[arg(
            long,
            value_name = "SECONDS",
            value_parser = clap::value_parser!(i64).range(0..),
            help_heading = "Performance / caching"
        )]
        cache_control_public_max_age_override: Option<i64>,
        /// Override `Cache-Control` max-age (seconds) sent to the browser. 0 = disable override.
        #[arg(
            long,
            value_name = "SECONDS",
            value_parser = clap::value_parser!(i64).range(0..),
            help_heading = "Performance / caching"
        )]
        cache_control_browser_max_age_override: Option<i64>,
        /// Cache error responses (4xx/5xx) briefly to shield the origin from
        /// thundering-herd retries.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Performance / caching")]
        cache_error_responses: Option<bool>,
        /// Perma-Cache target storage zone ID — content is permanently
        /// retained in this storage zone.
        #[arg(long, value_name = "ID", help_heading = "Performance / caching")]
        perma_cache_storage_zone_id: Option<i64>,
        /// Perma-Cache mode: `automatic` (retain everything) or `manual`
        /// (only what's explicitly pushed).
        #[arg(long, value_name = "TYPE", help_heading = "Performance / caching")]
        perma_cache_type: Option<PermaCacheTypeArg>,

        // ── Origin host / DNS (iter-46) ──────────────────────────────────────
        /// Override the `Host` header sent to the origin server.
        #[arg(long, value_name = "HOST", help_heading = "Origin host / DNS")]
        origin_host_header: Option<String>,
        /// Forward the original client `Host` header to the origin.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin host / DNS")]
        add_host_header: Option<bool>,
        /// Add a `Link: <url>; rel="canonical"` header to responses.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin host / DNS")]
        add_canonical_header: Option<bool>,
        /// DNS origin port override.
        #[arg(
            long,
            value_name = "PORT",
            value_parser = clap::value_parser!(i32).range(1..=65535),
            help_heading = "Origin host / DNS"
        )]
        dns_origin_port: Option<i32>,
        /// DNS origin scheme override (e.g. `https`).
        #[arg(long, value_name = "SCHEME", help_heading = "Origin host / DNS")]
        dns_origin_scheme: Option<String>,
        /// Follow HTTP redirects returned by the origin.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin host / DNS")]
        follow_redirects: Option<bool>,

        // ── Origin timeouts / retries (iter-46) ──────────────────────────────
        /// Seconds to wait for a TCP connection to the origin (1–60 s).
        #[arg(
            long,
            value_name = "SECONDS",
            value_parser = clap::value_parser!(i32).range(1..=60),
            help_heading = "Origin timeouts / retries"
        )]
        origin_connect_timeout: Option<i32>,
        /// Seconds to wait for the origin to send the first response byte (1–120 s).
        #[arg(
            long,
            value_name = "SECONDS",
            value_parser = clap::value_parser!(i32).range(1..=120),
            help_heading = "Origin timeouts / retries"
        )]
        origin_response_timeout: Option<i32>,
        /// Number of times to retry a failed origin request (0–5).
        #[arg(
            long,
            value_name = "COUNT",
            value_parser = clap::value_parser!(i32).range(0..=5),
            help_heading = "Origin timeouts / retries"
        )]
        origin_retries: Option<i32>,
        /// Retry when the origin returns a 5xx error response.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin timeouts / retries")]
        origin_retry_5xx_responses: Option<bool>,
        /// Retry when a connection to the origin times out.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin timeouts / retries")]
        origin_retry_connection_timeout: Option<bool>,
        /// Seconds to wait between retry attempts (0–60 s).
        #[arg(
            long,
            value_name = "SECONDS",
            value_parser = clap::value_parser!(i32).range(0..=60),
            help_heading = "Origin timeouts / retries"
        )]
        origin_retry_delay: Option<i32>,
        /// Retry when the origin response times out.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin timeouts / retries")]
        origin_retry_response_timeout: Option<bool>,

        // ── Origin shield (iter-46) ───────────────────────────────────────────
        /// Enable the origin shield — cache miss requests are funnelled through
        /// a single shield node to reduce origin load.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin shield")]
        enable_origin_shield: Option<bool>,
        /// Limit the number of concurrent requests forwarded to the shield node.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Origin shield")]
        origin_shield_enable_concurrency_limit: Option<bool>,
        /// Maximum concurrent requests the shield will forward to the origin.
        #[arg(long, value_name = "COUNT", help_heading = "Origin shield")]
        origin_shield_max_concurrent_requests: Option<i32>,
        /// Maximum number of requests queued at the shield node.
        #[arg(long, value_name = "COUNT", help_heading = "Origin shield")]
        origin_shield_max_queued_requests: Option<i32>,
        /// Seconds a queued shield request waits before being dropped.
        #[arg(long, value_name = "SECONDS", help_heading = "Origin shield")]
        origin_shield_queue_max_wait_time: Option<i32>,
        /// ISO code of the PoP to use as origin shield (e.g. `FR`, `NY`).
        #[arg(long, value_name = "CODE", help_heading = "Origin shield")]
        origin_shield_zone_code: Option<String>,

        // ── Routing / sticky sessions (iter-46) ──────────────────────────────
        /// Coalesce concurrent cache-miss requests for the same URL into a
        /// single upstream request.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Routing / sticky sessions")]
        enable_request_coalescing: Option<bool>,
        /// Seconds to wait for a coalesced request to complete before sending
        /// a new request to the origin (1–60 s).
        #[arg(
            long,
            value_name = "SECONDS",
            value_parser = clap::value_parser!(i32).range(1..=60),
            help_heading = "Routing / sticky sessions"
        )]
        request_coalescing_timeout: Option<i32>,
        /// Comma-separated routing filter names to apply.
        #[arg(
            long,
            value_name = "FILTERS",
            value_delimiter = ',',
            help_heading = "Routing / sticky sessions"
        )]
        routing_filters: Option<Vec<String>>,
        /// Sticky session mode: `none` or `cookie`.
        #[arg(long, value_name = "TYPE", help_heading = "Routing / sticky sessions")]
        sticky_session_type: Option<StickySessionTypeArg>,
        /// Name of the cookie used for sticky session affinity.
        #[arg(long, value_name = "NAME", help_heading = "Routing / sticky sessions")]
        sticky_session_cookie_name: Option<String>,
        /// Comma-separated request headers used to identify a sticky session client.
        #[arg(
            long,
            value_name = "HEADERS",
            value_delimiter = ',',
            help_heading = "Routing / sticky sessions"
        )]
        sticky_session_client_headers: Option<Vec<String>>,
        /// Pull Zone billing tier: `standard` or `volume`.
        #[arg(long, value_name = "TIER", help_heading = "Routing / sticky sessions")]
        pull_zone_tier_type: Option<PullZoneTierTypeArg>,

        // ── Firewall / rate limiting (iter-47) ───────────────────────────────
        /// ISO-3166-1 alpha-2 country codes to block (e.g. `CN,RU`).
        #[arg(
            long,
            value_name = "CODES",
            value_delimiter = ',',
            help_heading = "Firewall / rate limiting"
        )]
        blocked_countries: Option<Vec<String>>,
        /// ISO-3166-1 alpha-2 country codes to redirect to a cheaper PoP.
        #[arg(
            long,
            value_name = "CODES",
            value_delimiter = ',',
            help_heading = "Firewall / rate limiting"
        )]
        budget_redirected_countries: Option<Vec<String>>,
        /// IP addresses or CIDR ranges to block (e.g. `1.2.3.4,10.0.0.0/8`).
        #[arg(
            long,
            value_name = "IPS",
            value_delimiter = ',',
            help_heading = "Firewall / rate limiting"
        )]
        blocked_ips: Option<Vec<String>>,
        /// Allowed referrer domains (anti-hotlinking allowlist).
        #[arg(
            long,
            value_name = "DOMAINS",
            value_delimiter = ',',
            help_heading = "Firewall / rate limiting"
        )]
        allowed_referrers: Option<Vec<String>>,
        /// Blocked referrer domains (anti-hotlinking blocklist).
        #[arg(
            long,
            value_name = "DOMAINS",
            value_delimiter = ',',
            help_heading = "Firewall / rate limiting"
        )]
        blocked_referrers: Option<Vec<String>>,
        /// Block requests with no `Referer` header.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Firewall / rate limiting")]
        block_none_referrer: Option<bool>,
        /// Block HTTP POST requests to this pull zone.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Firewall / rate limiting")]
        block_post_requests: Option<bool>,
        /// Block requests to the root path (`/`) of this pull zone.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Firewall / rate limiting")]
        block_root_path_access: Option<bool>,
        /// Strip cookies from requests and responses.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Firewall / rate limiting")]
        disable_cookies: Option<bool>,
        /// Enable Shield DDoS protection for this pull zone.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Firewall / rate limiting")]
        shield_ddos_protection_enabled: Option<bool>,
        /// Shield DDoS protection mode: `detect-only`, `active-standard`, `active-aggressive`.
        #[arg(long, value_name = "MODE", help_heading = "Firewall / rate limiting")]
        shield_ddos_protection_type: Option<ShieldDDosProtectionTypeArg>,
        /// Maximum burst of requests above the rate limit before throttling.
        #[arg(
            long,
            value_name = "REQUESTS",
            value_parser = clap::value_parser!(i32).range(0..),
            help_heading = "Firewall / rate limiting"
        )]
        burst_size: Option<i32>,
        /// Maximum number of requests per second allowed from a single IP.
        #[arg(
            long,
            value_name = "REQ_PER_SEC",
            value_parser = clap::value_parser!(i32).range(0..),
            help_heading = "Firewall / rate limiting"
        )]
        request_limit: Option<i32>,
        /// Bytes served before rate limiting kicks in for a connection. Accepts
        /// fractional values to match the API's `double` type.
        #[arg(long, value_name = "BYTES", help_heading = "Firewall / rate limiting")]
        limit_rate_after: Option<f64>,
        /// Bytes per second allowed after `--limit-rate-after` bytes have been served.
        /// Accepts fractional values to match the API's `double` type.
        #[arg(
            long,
            value_name = "BYTES_PER_SEC",
            help_heading = "Firewall / rate limiting"
        )]
        limit_rate_per_second: Option<f64>,
        /// Maximum number of concurrent connections per IP address.
        #[arg(
            long,
            value_name = "COUNT",
            value_parser = clap::value_parser!(i32).range(0..),
            help_heading = "Firewall / rate limiting"
        )]
        connection_limit_per_ip_count: Option<i32>,
        /// Maximum number of concurrent WebSocket connections.
        #[arg(
            long,
            value_name = "COUNT",
            value_parser = clap::value_parser!(i32).range(0..),
            help_heading = "Firewall / rate limiting"
        )]
        max_web_socket_connections: Option<i32>,

        // ── Remaining toggles (iter-65) ──────────────────────────────────────
        /// Enable WebSocket connections for this pull zone.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Firewall / rate limiting")]
        enable_web_sockets: Option<bool>,
        /// Enable raw CDN access logging for this pull zone.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Log forwarding")]
        enable_logging: Option<bool>,
        /// Include additional request details (e.g. headers) in CDN logs.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Log forwarding")]
        enable_extended_logging: Option<bool>,
        /// Enable Bunny Image AI processing for this pull zone.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Optimizer")]
        enable_bunny_image_ai: Option<bool>,

        // ── Error pages (iter-74) ────────────────────────────────────────────
        /// Serve a custom HTML error page (set the markup with --error-page-custom-code).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Error pages")]
        error_page_enable_custom_code: Option<bool>,
        /// Custom HTML shown for error responses when custom code is enabled.
        #[arg(long, value_name = "HTML", help_heading = "Error pages")]
        error_page_custom_code: Option<String>,
        /// Embed an Atlassian Statuspage widget on error pages (set --error-page-statuspage-code).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Error pages")]
        error_page_enable_statuspage_widget: Option<bool>,
        /// Statuspage.io page code used by the error-page widget.
        #[arg(long, value_name = "CODE", help_heading = "Error pages")]
        error_page_statuspage_code: Option<String>,
        /// Hide bunny.net branding on default error pages (white-label).
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Error pages")]
        error_page_whitelabel: Option<bool>,

        // ── Preloading screen (iter-74) ──────────────────────────────────────
        /// Show a preloading (loading) screen while the page loads.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Preloading screen")]
        preloading_screen_enabled: Option<bool>,
        /// Custom HTML/JS for the preloading screen (requires --preloading-screen-code-enabled).
        #[arg(long, value_name = "HTML", help_heading = "Preloading screen")]
        preloading_screen_code: Option<String>,
        /// Logo image URL shown on the preloading screen.
        #[arg(long, value_name = "URL", help_heading = "Preloading screen")]
        preloading_screen_logo_url: Option<String>,
        /// Show the preloading screen only on a visitor's first visit.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Preloading screen")]
        preloading_screen_show_on_first_visit: Option<bool>,
        /// Preloading screen colour theme: dark, light.
        #[arg(long, value_name = "THEME", help_heading = "Preloading screen")]
        preloading_screen_theme: Option<PreloadingScreenThemeArg>,
        /// Use the custom --preloading-screen-code instead of the built-in screen.
        #[arg(long, action = clap::ArgAction::Set, help_heading = "Preloading screen")]
        preloading_screen_code_enabled: Option<bool>,
        /// Delay in milliseconds before the preloading screen is shown.
        #[arg(
            long,
            value_name = "MS",
            value_parser = clap::value_parser!(i32).range(0..),
            help_heading = "Preloading screen"
        )]
        preloading_screen_delay: Option<i32>,

        // ── Edge / middleware scripting (iter-74) ────────────────────────────
        /// Attach an edge script by ID (from `hoppy script list`). Use -1 to detach.
        #[arg(long, value_name = "ID", help_heading = "Scripting")]
        edge_script_id: Option<i64>,
        /// Attach a middleware script by ID (from `hoppy script list`). Use -1 to detach.
        #[arg(long, value_name = "ID", help_heading = "Scripting")]
        middleware_script_id: Option<i64>,
        /// Phase the edge script runs in: cache (default, on cache miss), load-balancer, pre-cache (before the cache lookup, every request). The old names on-request/on-response still work (= cache/load-balancer).
        #[arg(long, value_name = "PHASE", help_heading = "Scripting")]
        edge_script_execution_phase: Option<EdgeScriptExecutionPhaseArg>,

        // ── Magic Containers origin (iter-74) ────────────────────────────────
        /// Point the origin at a Magic Containers app ID (from `hoppy container app list`).
        #[arg(long, value_name = "APP_ID", help_heading = "Magic Containers origin")]
        magic_containers_app_id: Option<String>,
        /// Magic Containers endpoint ID to route to (from `hoppy container endpoint list`).
        #[arg(
            long,
            value_name = "ENDPOINT_ID",
            help_heading = "Magic Containers origin"
        )]
        magic_containers_endpoint_id: Option<String>,
    },
    /// Delete a pull zone
    Delete {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Rotate the token-authentication security key of a pull zone.
    ///
    /// This invalidates every URL currently signed with the old
    /// `ZoneSecurityKey`. The new key is not returned by the reset call; hoppy
    /// re-fetches the zone and prints it, redacted unless the global `--reveal`
    /// flag is set.
    ResetSecurityKey {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Purge pull zone cache
    Purge {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Limit purge to a specific cache tag
        #[arg(long)]
        cache_tag: Option<String>,
    },
    /// Get pull zone statistics
    Statistics {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Statistics type: optimizer, origin-shield, safehop
        #[arg(long, value_name = "TYPE")]
        r#type: String,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
        /// Show hourly granularity
        #[arg(long)]
        hourly: bool,
    },
    /// Manage pull zone hostnames and SSL
    Hostname {
        #[command(subcommand)]
        action: PullZoneHostnameAction,
    },
    /// Manage pull zone edge rules
    EdgeRule {
        #[command(subcommand)]
        action: EdgeRuleAction,
    },
    /// Manage pull zone referrer access control (anti-hotlinking)
    Referrer {
        #[command(subcommand)]
        action: PullZoneReferrerAction,
    },
    /// Manage pull zone IP block list
    Ip {
        #[command(subcommand)]
        action: PullZoneIpAction,
    },
}

#[derive(Subcommand)]
pub enum PullZoneReferrerAction {
    /// List allowed and blocked referrers for a pull zone
    List {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Add a hostname to the allowed referrer list
    Allow {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern (e.g. example.com or *.example.com)
        #[arg(long)]
        value: String,
    },
    /// Remove a hostname from the allowed referrer list
    RemoveAllowed {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern to remove
        #[arg(long)]
        value: String,
    },
    /// Add a hostname to the blocked referrer list
    Block {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern (e.g. example.com or *.example.com)
        #[arg(long)]
        value: String,
    },
    /// Remove a hostname from the blocked referrer list
    RemoveBlocked {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern to remove
        #[arg(long)]
        value: String,
    },
}

#[derive(Subcommand)]
pub enum PullZoneIpAction {
    /// List blocked IPs for a pull zone
    List {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Block an IP address (single IP or CIDR range)
    Block {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// IP address or CIDR range to block (e.g. 1.2.3.4 or 10.0.0.0/8)
        #[arg(long)]
        value: String,
    },
    /// Unblock an IP address
    Unblock {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// IP address or CIDR range to unblock
        #[arg(long)]
        value: String,
    },
}

#[derive(Subcommand)]
pub enum EdgeRuleAction {
    /// List edge rules on a pull zone
    List {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Add an edge rule to a pull zone
    Add {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Rule description
        #[arg(long)]
        description: Option<String>,
        /// Action type (e.g. redirect, block-request, set-response-header)
        #[arg(long)]
        action_type: String,
        /// First action parameter (meaning depends on action type)
        #[arg(long)]
        action_param1: Option<String>,
        /// Second action parameter (meaning depends on action type)
        #[arg(long)]
        action_param2: Option<String>,
        /// How triggers are combined: match-any (default), match-all, match-none
        #[arg(long, default_value = "match-any")]
        trigger_matching_type: String,
        /// Trigger in type:pattern1,pattern2 format (repeatable)
        #[arg(long = "trigger")]
        triggers: Vec<String>,
    },
    /// Update an existing edge rule
    Update {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// GUID of the edge rule to update
        #[arg(long)]
        rule_id: String,
        /// Rule description
        #[arg(long)]
        description: Option<String>,
        /// Action type (e.g. redirect, block-request, set-response-header)
        #[arg(long)]
        action_type: String,
        /// First action parameter (meaning depends on action type)
        #[arg(long)]
        action_param1: Option<String>,
        /// Second action parameter (meaning depends on action type)
        #[arg(long)]
        action_param2: Option<String>,
        /// How triggers are combined: match-any (default), match-all, match-none
        #[arg(long, default_value = "match-any")]
        trigger_matching_type: String,
        /// Trigger in type:pattern1,pattern2 format (repeatable)
        #[arg(long = "trigger")]
        triggers: Vec<String>,
    },
    /// Delete an edge rule from a pull zone
    Delete {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// GUID of the edge rule to delete
        #[arg(long)]
        rule_id: String,
    },
    /// Enable or disable an edge rule
    Enable {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// GUID of the edge rule
        #[arg(long)]
        rule_id: String,
        /// Whether to enable (true) or disable (false) the rule
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
    },
}

#[derive(Subcommand)]
pub enum PullZoneHostnameAction {
    /// Add a custom hostname.
    ///
    /// EXAMPLES:
    ///   # 1. Attach the hostname
    ///   hoppy pull-zone hostname add --id 1001 --hostname cdn.example.com
    ///
    ///   # 2. Issue a free Let's Encrypt cert (CNAME must already point at b-cdn.net)
    ///   hoppy pull-zone hostname load-free-cert --hostname cdn.example.com
    ///
    ///   # 3. Force HTTPS
    ///   hoppy pull-zone hostname force-ssl --id 1001 \
    ///     --hostname cdn.example.com --enabled true
    Add {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Custom hostname to attach (e.g. cdn.example.com)
        #[arg(long)]
        hostname: String,
    },
    /// Remove a custom hostname
    Remove {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Custom hostname to remove
        #[arg(long)]
        hostname: String,
    },
    /// Load a free Let's Encrypt SSL certificate
    LoadFreeCert {
        /// The hostname to issue the certificate for
        #[arg(long)]
        hostname: String,
    },
    /// Set Force SSL on a hostname
    ForceSsl {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Hostname to configure Force SSL on
        #[arg(long)]
        hostname: String,
        /// Enable or disable Force SSL
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
    },
    /// Add a custom SSL certificate (certificate and key must be Base64-encoded PEM)
    AddCert {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Hostname the certificate applies to
        #[arg(long)]
        hostname: String,
        /// Base64-encoded PEM certificate
        #[arg(long)]
        certificate: String,
        /// Base64-encoded PEM private key
        #[arg(long)]
        key: String,
    },
    /// Remove the SSL certificate from a hostname
    RemoveCert {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Hostname to remove the certificate from
        #[arg(long)]
        hostname: String,
    },
    /// Switch the private-key algorithm (RSA or EC) of a hostname's certificate
    UpdateKeyType {
        /// Pull zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Hostname whose certificate key type is being changed
        #[arg(long)]
        hostname: String,
        /// Private-key algorithm: rsa (2048-bit) or ec (elliptic curve)
        #[arg(long, value_name = "TYPE")]
        key_type: PullZonePrivateKeyTypeArg,
    },
    /// Request an SSL certificate for a hostname whose DNS is hosted outside bunny.net.
    ///
    /// This is step 1 of a two-step flow. It returns the DNS validation records
    /// you must publish at your external DNS provider. Once those records are
    /// live, run `complete-external-cert` for the same hostname to finish
    /// issuance.
    ///
    /// EXAMPLES:
    ///   # 1. Request the certificate and read the validation records
    ///   hoppy pull-zone hostname request-external-cert --hostname cdn.example.com
    ///
    ///   # 2. After publishing the records at your DNS provider, complete it
    ///   hoppy pull-zone hostname complete-external-cert --hostname cdn.example.com
    RequestExternalCert {
        /// Hostname to request the external-DNS certificate for
        #[arg(long)]
        hostname: String,
    },
    /// Complete external-DNS certificate issuance after publishing the validation records.
    ///
    /// Run this only after the DNS records returned by `request-external-cert`
    /// have propagated at your external DNS provider.
    CompleteExternalCert {
        /// Hostname to complete the external-DNS certificate for
        #[arg(long)]
        hostname: String,
    },
}

// -- Storage Zone --

#[derive(Subcommand)]
pub enum StorageZoneAction {
    /// List all storage zones
    List {
        /// Filter by name
        #[arg(long)]
        search: Option<String>,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<u32>,
        /// Include soft-deleted storage zones in the results
        #[arg(long)]
        include_deleted: bool,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get a specific storage zone
    Get {
        /// Storage zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Check whether a storage zone name is available before creating it.
    Check {
        /// Storage zone name to check
        #[arg(long)]
        name: String,
    },
    /// List the storage regions available for creating storage zones.
    Regions,
    /// Create a new storage zone.
    ///
    /// EXAMPLES:
    ///   # Create a zone in Frankfurt
    ///   hoppy storage-zone create --name my-assets --region DE
    ///
    ///   # Create a multi-region zone
    ///   hoppy storage-zone create --name global-assets --region NY \
    ///     --replication-regions DE,SG,SYD
    ///
    ///   # After creation, retrieve credentials with `--reveal`:
    ///   hoppy storage-zone get --reveal --id <id>
    Create {
        /// Storage zone name (used as the hostname prefix for the storage endpoint).
        #[arg(long)]
        name: String,
        /// Primary region (e.g. DE, NY, LA, SG, SYD)
        #[arg(long)]
        region: String,
        /// Replication regions (comma-separated or repeated flags)
        #[arg(long, value_delimiter = ',')]
        replication_regions: Vec<String>,
        /// Storage zone tier
        #[arg(long, value_enum)]
        zone_tier: Option<StorageZoneTierArg>,
        /// Turn FTP access on or off (bunny's default: off). FTP is unencrypted
        /// and uses the zone password.
        #[arg(long)]
        ftp_enabled: Option<bool>,
        /// Turn SFTP access on or off
        #[arg(long)]
        sftp_enabled: Option<bool>,
    },
    /// Update a storage zone
    Update {
        /// Storage zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Rewrite 404 responses to 200 (useful for SPAs).
        #[arg(long)]
        rewrite_404_to_200: Option<bool>,
        /// Path to a custom 404 file served in place of the default error page.
        #[arg(long)]
        custom_404_file_path: Option<String>,
        /// HTTP/HTTPS origin URL for the storage zone (when used as an origin mirror).
        #[arg(long)]
        origin_url: Option<String>,
        /// Turn FTP access on or off. FTP is unencrypted and uses the zone password.
        #[arg(long)]
        ftp_enabled: Option<bool>,
        /// Turn SFTP access on or off
        #[arg(long)]
        sftp_enabled: Option<bool>,
    },
    /// Delete a storage zone.
    ///
    /// WARNING: by default bunny.net also deletes every pull zone linked to this
    /// storage zone. Pass `--keep-linked-pull-zones` to keep them.
    Delete {
        /// Storage zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Keep pull zones linked to this storage zone instead of deleting them.
        ///
        /// The upstream default deletes linked pull zones; this flag opts out.
        #[arg(long)]
        keep_linked_pull_zones: bool,
    },
    /// Rotate the primary password (access key) of a storage zone.
    ///
    /// The new password is not returned by the reset call; hoppy re-fetches the
    /// zone and prints it, redacted unless the global `--reveal` flag is set.
    ResetPassword {
        /// Storage zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Rotate the read-only password of a storage zone.
    ///
    /// The new password is redacted unless the global `--reveal` flag is set.
    ResetReadOnlyPassword {
        /// Storage zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Get statistics for a storage zone
    Statistics {
        /// Storage zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
    },
    /// Get egress statistics for a storage zone (per-protocol totals + charts).
    Egress {
        /// Storage zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
        /// Return per-hour buckets instead of the coarser default granularity.
        #[arg(long)]
        hourly: bool,
    },
}

// -- Storage (file operations) --

#[derive(Subcommand)]
pub enum StorageAction {
    /// Upload a file.
    ///
    /// EXAMPLES:
    ///   # Upload with an integrity checksum computed locally
    ///   hoppy storage upload --zone my-zone --remote-path a.bin --file ./a.bin --checksum
    ///
    ///   # Upload with a pre-computed SHA-256 (any case; sent uppercase)
    ///   hoppy storage upload --zone my-zone --remote-path a.bin --file ./a.bin \
    ///     --checksum 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
    Upload {
        /// Storage zone name
        #[arg(long)]
        zone: String,
        /// Remote path (e.g. images/photo.jpg)
        #[arg(long)]
        remote_path: String,
        /// Local file to upload
        #[arg(long)]
        file: String,
        /// Storage region hostname prefix (e.g. storage, la, sg, syd)
        #[arg(long, default_value = "storage")]
        region: String,
        /// Send a SHA-256 `Checksum` header so the server verifies integrity.
        ///
        /// Pass `--checksum <hex>` to supply a pre-computed digest (case-insensitive;
        /// it is uppercased before sending), or bare `--checksum` to compute the
        /// digest locally by streaming over the file.
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        checksum: Option<String>,
    },
    /// Download a file
    Download {
        /// Storage zone name
        #[arg(long)]
        zone: String,
        /// Remote path (e.g. images/photo.jpg)
        #[arg(long)]
        remote_path: String,
        /// Local file path to write the downloaded file (defaults to stdout if omitted)
        #[arg(long)]
        file: Option<String>,
        /// Storage region hostname prefix (e.g. storage, la, sg, syd)
        #[arg(long, default_value = "storage")]
        region: String,
    },
    /// List files
    Ls {
        /// Storage zone name
        #[arg(long)]
        zone: String,
        /// Remote directory path (empty for root)
        #[arg(long, default_value = "")]
        remote_path: String,
        /// Storage region hostname prefix (e.g. storage, la, sg, syd)
        #[arg(long, default_value = "storage")]
        region: String,
    },
    /// Delete a file, or a whole directory (recursively).
    ///
    /// A `--remote-path` with a trailing slash (e.g. `images/`) targets the
    /// directory URL form and recursively deletes the directory and everything
    /// under it. Without a trailing slash the path is treated as a single file.
    Rm {
        /// Storage zone name
        #[arg(long)]
        zone: String,
        /// Remote path. Trailing slash (e.g. `images/`) = recursive directory delete.
        #[arg(long)]
        remote_path: String,
        /// Storage region hostname prefix (e.g. storage, la, sg, syd)
        #[arg(long, default_value = "storage")]
        region: String,
    },
}

// -- DNS --

#[derive(Subcommand)]
pub enum DnsAction {
    /// Manage DNS zones
    Zone {
        #[command(subcommand)]
        action: DnsZoneAction,
    },
    /// Manage DNS records
    Record {
        #[command(subcommand)]
        action: DnsRecordAction,
    },
}

#[derive(Subcommand)]
pub enum DnsZoneAction {
    /// List DNS zones
    List {
        /// Filter by domain
        #[arg(long)]
        search: Option<String>,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<u32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get a specific DNS zone
    Get {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Create a DNS zone
    Create {
        /// Domain name for the new DNS zone (e.g. example.com)
        #[arg(long)]
        domain: String,
    },
    /// Update a DNS zone
    Update {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Enable custom nameservers
        #[arg(long)]
        custom_nameservers_enabled: Option<bool>,
        /// Primary nameserver
        #[arg(long)]
        nameserver1: Option<String>,
        /// Secondary nameserver
        #[arg(long)]
        nameserver2: Option<String>,
        /// SOA email address
        #[arg(long)]
        soa_email: Option<String>,
        /// Enable query logging
        #[arg(long)]
        logging_enabled: Option<bool>,
        /// Enable IP anonymization in logs
        #[arg(long)]
        logging_ip_anonymization_enabled: Option<bool>,
        /// Last-octet anonymization mode when IP anonymization is enabled:
        /// `one-digit` (replace last octet with a single digit) or `drop`
        /// (remove the last octet entirely).
        #[arg(long, value_name = "MODE")]
        log_anonymization_type: Option<String>,
    },
    /// Delete a DNS zone
    Delete {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Check whether a domain is available as a DNS zone before creating it.
    Check {
        /// Domain name to check (e.g. example.com)
        #[arg(long)]
        domain: String,
    },
    /// Get statistics for a DNS zone
    Statistics {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
    },
    /// Export DNS zone as a BIND zone file (text and table both emit raw BIND; --format json wraps it in {"Bind": ...})
    Export {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Import DNS records from a BIND zone file
    Import {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Path to zone file (reads from stdin if omitted)
        #[arg(long)]
        file: Option<String>,
    },
    /// Manage DNSSEC for a DNS zone
    Dnssec {
        #[command(subcommand)]
        action: DnsDnssecAction,
    },
    /// Issue a free wildcard TLS certificate for a DNS zone.
    ///
    /// The zone must be properly delegated to bunny.net nameservers — the
    /// certificate authority needs to validate the domain via DNS challenge.
    /// If the zone isn't delegated, the API returns an error.
    IssueCert {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Scan a zone (or domain) for pre-existing DNS records and view results.
    ///
    /// Scans run asynchronously: `scan start` triggers a job and returns
    /// immediately, `scan results` fetches the latest job's findings.
    Scan {
        #[command(subcommand)]
        action: DnsScanAction,
    },
}

#[derive(Subcommand)]
pub enum DnsDnssecAction {
    /// Enable DNSSEC and display the DS record details to copy to your registrar.
    Enable {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Disable DNSSEC.
    ///
    /// WARNING: if DS records are still configured at your registrar,
    /// disabling DNSSEC at bunny.net will break resolution. Remove the DS
    /// records from your registrar first.
    Disable {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Show the current DNSSEC status (read from the DNS zone metadata).
    Status {
        /// DNS zone ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
}

#[derive(Subcommand)]
pub enum DnsScanAction {
    /// Trigger a background record-discovery scan.
    ///
    /// Provide either `--id <zone-id>` for an existing zone or `--domain
    /// <domain>` to scan before creating the zone (but not both).
    #[command(group = clap::ArgGroup::new("scan_target").required(true).args(["id", "domain"]))]
    Start {
        /// DNS Zone ID (use this for existing zones)
        #[arg(long, conflicts_with = "domain")]
        id: Option<i64>,
        /// Domain name (use this for pre-zone-creation scans)
        #[arg(long, conflicts_with = "id")]
        domain: Option<String>,
    },
    /// Show the latest scan results for a zone.
    ///
    /// Provide either `--id <zone-id>` for an existing zone or `--domain
    /// <domain>` (looked up via the zone list). At least one is required;
    /// they are mutually exclusive.
    ///
    /// Note: the bunny.net API only exposes scan results keyed by zone id.
    /// `--domain` resolves to a zone id by searching the zone list, so it
    /// only works once the zone has been created. For a pre-onboarding
    /// scan, create the zone first via `hoppy dns zone create --domain
    /// <d>` and then re-run this command.
    #[command(group = clap::ArgGroup::new("scan_results_target").required(true).args(["id", "domain"]))]
    Results {
        /// DNS Zone ID (use this for existing zones)
        #[arg(long, conflicts_with = "domain")]
        id: Option<i64>,
        /// Domain name (resolved to a zone id via the zone list)
        #[arg(long, conflicts_with = "id")]
        domain: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum DnsRecordAction {
    /// List records in a DNS zone.
    ///
    /// Backed by the dedicated `GET /dnszone/{id}/records` endpoint (paginated).
    List {
        /// DNS zone ID
        #[arg(long = "id", alias = "zone-id", value_name = "ID")]
        zone_id: i64,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<u32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Add a DNS record.
    ///
    /// EXAMPLES:
    ///   hoppy dns record add --id 50001 --type A    --value 192.0.2.1
    ///   hoppy dns record add --id 50001 --type CNAME --name www --value example.com
    ///   hoppy dns record add --id 50001 --type MX    --value mail.example.com --priority 10
    ///   hoppy dns record add --id 50001 --type CAA   --value letsencrypt.org --tag issue --flags 0
    ///   hoppy dns record add --id 50001 --type PullZone --value @ --pull-zone-id 1234
    ///   hoppy dns record add --id 50001 --type A --value 192.0.2.1 \
    ///     --smart-routing-type geolocation --geolocation-latitude 51.5 --geolocation-longitude -0.1
    ///
    /// Linked records: `--type PullZone` needs `--pull-zone-id`, `--type
    /// Script` needs `--script-id`. Smart routing (`--smart-routing-type`),
    /// health monitoring (`--monitor-type`), and geolocation/latency targeting
    /// are configured with the matching flags below.
    Add {
        /// DNS zone ID
        #[arg(long = "id", alias = "zone-id", value_name = "ID")]
        zone_id: i64,
        /// Record type (case-insensitive). Commonly used: A, AAAA, CNAME,
        /// TXT, MX, SRV, CAA, PTR, NS. Also accepted by the bunny API:
        /// Redirect, Flatten, PullZone, Script, SVCB, HTTPS, TLSA. Some
        /// of these are smart-routing-only (`Flatten`, `PullZone`) and may
        /// fail with the API's own error if the zone or value is incompatible.
        #[arg(long, value_name = "TYPE")]
        r#type: String,
        /// Record name (subdomain, omit for apex)
        #[arg(long)]
        name: Option<String>,
        /// Record value (IP address, hostname, text, etc.)
        #[arg(long)]
        value: String,
        /// TTL in seconds
        #[arg(long)]
        ttl: Option<i32>,
        /// Priority (for MX, SRV)
        #[arg(long)]
        priority: Option<i32>,
        /// Weight (for weighted/smart routing)
        #[arg(long)]
        weight: Option<i32>,
        /// Port (for SRV records)
        #[arg(long)]
        port: Option<i32>,
        /// Flags (for CAA records)
        #[arg(long)]
        flags: Option<u8>,
        /// Tag (for CAA records, e.g. "issue", "issuewild")
        #[arg(long)]
        tag: Option<String>,
        /// Linked Pull Zone ID (for --type PullZone records)
        #[arg(long)]
        pull_zone_id: Option<i64>,
        /// Linked Edge Script ID (for --type Script records)
        #[arg(long)]
        script_id: Option<i64>,
        /// Enable acceleration through the linked Pull Zone (true|false)
        #[arg(long)]
        accelerated: Option<bool>,
        /// Smart-routing mode: none, latency, or geolocation
        #[arg(long, value_name = "MODE")]
        smart_routing_type: Option<String>,
        /// Health-monitor mode: none, ping, http, or monitor
        #[arg(long, value_name = "MODE")]
        monitor_type: Option<String>,
        /// Latitude for geolocation smart routing (negative values allowed)
        #[arg(long, allow_hyphen_values = true)]
        geolocation_latitude: Option<f64>,
        /// Longitude for geolocation smart routing (negative values allowed)
        #[arg(long, allow_hyphen_values = true)]
        geolocation_longitude: Option<f64>,
        /// Latency-zone identifier for latency smart routing
        #[arg(long)]
        latency_zone: Option<String>,
        /// Automatically issue a TLS certificate for this record (true|false)
        #[arg(long)]
        auto_ssl_issuance: Option<bool>,
        /// Disable the record without deleting it (true|false)
        #[arg(long)]
        disabled: Option<bool>,
        /// Comment
        #[arg(long)]
        comment: Option<String>,
    },
    /// Update a DNS record.
    ///
    /// Every field is optional. Unspecified fields keep their current value:
    /// the handler reads the record first (via the zone), then patches, so
    /// `--type` / `--value` no longer have to be re-supplied and SRV/CAA
    /// fields (`--port` / `--flags` / `--tag`) survive the round-trip.
    Update {
        /// DNS zone ID
        #[arg(long)]
        zone_id: i64,
        /// DNS record ID
        #[arg(long)]
        record_id: i64,
        /// Record type (A, AAAA, CNAME, TXT, MX, SRV, CAA, PTR, NS, SVCB, HTTPS, TLSA, Redirect, Flatten, PullZone, Script; case-insensitive)
        #[arg(long, value_name = "TYPE")]
        r#type: Option<String>,
        /// Record value
        #[arg(long)]
        value: Option<String>,
        /// Record name (subdomain)
        #[arg(long)]
        name: Option<String>,
        /// TTL in seconds
        #[arg(long)]
        ttl: Option<i32>,
        /// Priority (for MX, SRV)
        #[arg(long)]
        priority: Option<i32>,
        /// Weight
        #[arg(long)]
        weight: Option<i32>,
        /// Port (for SRV records)
        #[arg(long)]
        port: Option<i32>,
        /// Flags (for CAA records)
        #[arg(long)]
        flags: Option<u8>,
        /// Tag (for CAA records, e.g. "issue", "issuewild")
        #[arg(long)]
        tag: Option<String>,
        /// Linked Pull Zone ID (for PullZone records)
        #[arg(long)]
        pull_zone_id: Option<i64>,
        /// Linked Edge Script ID (for Script records)
        #[arg(long)]
        script_id: Option<i64>,
        /// Enable acceleration through the linked Pull Zone (true|false)
        #[arg(long)]
        accelerated: Option<bool>,
        /// Smart-routing mode: none, latency, or geolocation
        #[arg(long, value_name = "MODE")]
        smart_routing_type: Option<String>,
        /// Health-monitor mode: none, ping, http, or monitor
        #[arg(long, value_name = "MODE")]
        monitor_type: Option<String>,
        /// Latitude for geolocation smart routing (negative values allowed)
        #[arg(long, allow_hyphen_values = true)]
        geolocation_latitude: Option<f64>,
        /// Longitude for geolocation smart routing (negative values allowed)
        #[arg(long, allow_hyphen_values = true)]
        geolocation_longitude: Option<f64>,
        /// Latency-zone identifier for latency smart routing
        #[arg(long)]
        latency_zone: Option<String>,
        /// Automatically issue a TLS certificate for this record (true|false)
        #[arg(long)]
        auto_ssl_issuance: Option<bool>,
        /// Disable the record without deleting it (true|false)
        #[arg(long)]
        disabled: Option<bool>,
        /// Comment
        #[arg(long)]
        comment: Option<String>,
    },
    /// Delete a DNS record
    Delete {
        /// DNS zone ID
        #[arg(long)]
        zone_id: i64,
        /// DNS record ID
        #[arg(long)]
        record_id: i64,
    },
}

// -- Stream --

#[derive(Subcommand)]
pub enum StreamAction {
    /// Manage video libraries
    Library {
        #[command(subcommand)]
        action: StreamLibraryAction,
    },
    /// Manage videos
    Video {
        #[command(subcommand)]
        action: StreamVideoAction,
    },
    /// Manage video collections
    Collection {
        #[command(subcommand)]
        action: StreamCollectionAction,
    },
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // Update carries the full settings body as Option<T> flags; clap boxes internally
pub enum StreamLibraryAction {
    /// List video libraries
    ///
    /// The table/text output omits `ApiKey` and `ReadOnlyApiKey`. JSON
    /// output redacts them by default; pass the global `--reveal` flag
    /// to print the raw values in JSON.
    List {
        /// Filter by name
        #[arg(long)]
        search: Option<String>,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<u32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get a specific video library
    ///
    /// `ApiKey` and `ReadOnlyApiKey` are redacted by default in every
    /// output format. Pass the global `--reveal` flag to print the raw
    /// values.
    Get {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Create a video library
    ///
    /// The response includes `ApiKey` and `ReadOnlyApiKey`, which are
    /// redacted by default. Pass the global `--reveal` flag to capture
    /// the new credentials in scripts.
    Create {
        /// Display name for the new video library.
        #[arg(long)]
        name: String,
    },
    /// Update a video library's settings
    ///
    /// Exposes the full `VideoLibraryUpdateModel` settings body: encoding /
    /// resolution / codec settings, player configuration, webhook, token /
    /// referrer access control, DRM, and transcription defaults. Only the
    /// flags you pass are sent — everything else is left untouched.
    Update {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// New display name for the library.
        #[arg(long)]
        name: Option<String>,
        /// Allow viewers to directly download or play the original video.
        #[arg(long)]
        allow_direct_play: Option<bool>,
        /// Generate MP4 fallback renditions for compatibility with older players.
        #[arg(long)]
        enable_mp4_fallback: Option<bool>,
        /// Overlay a watermark on encoded video renditions.
        #[arg(long)]
        has_watermark: Option<bool>,
        /// Comma-separated encoding resolutions (e.g. 240p,360p,480p,720p,1080p).
        #[arg(long)]
        enabled_resolutions: Option<String>,
        /// Output codec configuration (e.g. x264,vp9,hevc,av1).
        #[arg(long)]
        output_codecs: Option<String>,
        /// Keep the original uploaded files after encoding.
        #[arg(long)]
        keep_original_files: Option<bool>,
        /// Enable Just-In-Time encoding for the library.
        #[arg(long)]
        jit_encoding_enabled: Option<bool>,
        /// Allow playback to start before encoding fully completes.
        #[arg(long)]
        allow_early_play: Option<bool>,
        /// Player key color (hex, e.g. #ff8800).
        #[arg(long)]
        player_key_color: Option<String>,
        /// Caption font size in pixels.
        #[arg(long)]
        captions_font_size: Option<i32>,
        /// Caption font color (hex).
        #[arg(long)]
        captions_font_color: Option<String>,
        /// Caption background color/style.
        #[arg(long)]
        captions_background: Option<String>,
        /// Player font family.
        #[arg(long)]
        font_family: Option<String>,
        /// Player UI language (ISO 639-1, e.g. en).
        #[arg(long)]
        ui_language: Option<String>,
        /// Player controls configuration string.
        #[arg(long)]
        controls: Option<String>,
        /// Available playback speeds (comma-separated, e.g. 0.5,1,1.5,2).
        #[arg(long)]
        playback_speeds: Option<String>,
        /// VAST ad tag URL.
        #[arg(long)]
        vast_tag_url: Option<String>,
        /// Custom HTML injected into the player page.
        #[arg(long)]
        custom_html: Option<String>,
        /// Show the engagement heatmap on the player.
        #[arg(long)]
        show_heatmap: Option<bool>,
        /// Remember playback position across sessions.
        #[arg(long)]
        remember_player_position: Option<bool>,
        /// Webhook URL for encoding/status notifications.
        #[arg(long)]
        webhook_url: Option<String>,
        /// Require a signed token to access videos.
        #[arg(long)]
        enable_token_authentication: Option<bool>,
        /// Bind signed tokens to the requester's IP address.
        #[arg(long)]
        enable_token_ip_verification: Option<bool>,
        /// Block requests with no Referer header.
        #[arg(long)]
        block_none_referrer: Option<bool>,
        /// Enable DRM protection for the library.
        #[arg(long)]
        enable_drm: Option<bool>,
        /// Enable automatic transcription by default.
        #[arg(long)]
        enable_transcribing: Option<bool>,
        /// Auto-generate titles from transcription.
        #[arg(long)]
        enable_transcribing_title_generation: Option<bool>,
        /// Auto-generate descriptions from transcription.
        #[arg(long)]
        enable_transcribing_description_generation: Option<bool>,
        /// Auto-generate chapters from transcription.
        #[arg(long)]
        enable_transcribing_chapters_generation: Option<bool>,
        /// Auto-generate highlight moments from transcription.
        #[arg(long)]
        enable_transcribing_moments_generation: Option<bool>,
        /// Caption languages to transcribe into (ISO 639-1, repeatable).
        #[arg(long = "transcribing-caption-language")]
        transcribing_caption_languages: Vec<String>,
        /// Enable AI content tagging.
        #[arg(long)]
        enable_content_tagging: Option<bool>,
    },
    /// Delete a video library
    Delete {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Manage allowed / blocked referrers for a video library
    Referrer {
        #[command(subcommand)]
        action: StreamLibraryReferrerAction,
    },
    /// Manage the video library watermark image
    Watermark {
        #[command(subcommand)]
        action: StreamLibraryWatermarkAction,
    },
    /// List the languages supported for the player / transcription
    Languages {},
    /// Rotate the API key of a video library.
    ///
    /// The new key is not returned by the reset call; hoppy re-fetches the
    /// library and prints it, redacted unless the global `--reveal` flag is set.
    ResetApiKey {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Rotate the read-only API key of a video library.
    ///
    /// The new key is redacted unless the global `--reveal` flag is set.
    ResetReadOnlyApiKey {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Get statistics for a video library
    Statistics {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
        /// Show hourly granularity
        #[arg(long)]
        hourly: bool,
        /// Filter by video GUID
        #[arg(long)]
        video_guid: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum StreamLibraryReferrerAction {
    /// Add a hostname to the allowed-referrer list
    Allow {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern (e.g. example.com or *.example.com)
        #[arg(long)]
        value: String,
    },
    /// Remove a hostname from the allowed-referrer list
    RemoveAllowed {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern to remove
        #[arg(long)]
        value: String,
    },
    /// Add a hostname to the blocked-referrer list
    Block {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern (e.g. example.com or *.example.com)
        #[arg(long)]
        value: String,
    },
    /// Remove a hostname from the blocked-referrer list
    RemoveBlocked {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Referrer hostname pattern to remove
        #[arg(long)]
        value: String,
    },
}

#[derive(Subcommand)]
pub enum StreamLibraryWatermarkAction {
    /// Upload a watermark image for the library (streamed from disk)
    Set {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Local path to the watermark image file
        #[arg(long)]
        file: String,
    },
    /// Remove the watermark image from the library
    Delete {
        /// Stream library ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
}

#[derive(Subcommand)]
pub enum StreamVideoAction {
    /// List videos in a library
    List {
        /// Video library ID
        #[arg(long = "id", alias = "library-id", value_name = "ID")]
        library_id: i64,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        items_per_page: Option<u32>,
        /// Filter by title
        #[arg(long)]
        search: Option<String>,
        /// Filter by collection GUID
        #[arg(long)]
        collection: Option<String>,
        /// Sort order
        #[arg(long)]
        order_by: Option<String>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get a specific video
    Get {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
    },
    /// Upload a video file (two-step: create + upload binary)
    Upload {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Local file path to upload
        #[arg(long)]
        file: String,
        /// Title for the video (defaults to filename)
        #[arg(long)]
        title: Option<String>,
        /// Collection GUID to assign the video to
        #[arg(long)]
        collection_id: Option<String>,
        /// Enable Just-In-Time encoding for this upload
        #[arg(long)]
        jit_enabled: Option<bool>,
        /// Comma-separated resolutions to encode (e.g. 720p,1080p)
        #[arg(long)]
        enabled_resolutions: Option<String>,
        /// Comma-separated output codecs (e.g. x264,vp9)
        #[arg(long)]
        enabled_output_codecs: Option<String>,
        /// Enable automatic transcription for this upload
        #[arg(long)]
        transcribe_enabled: Option<bool>,
        /// Comma-separated transcription target languages (ISO 639-1)
        #[arg(long)]
        transcribe_languages: Option<String>,
        /// Source language of the video (ISO 639-1, e.g. en)
        #[arg(long)]
        source_language: Option<String>,
        /// Generate a title from the video content
        #[arg(long)]
        generate_title: Option<bool>,
        /// Generate a description from the video content
        #[arg(long)]
        generate_description: Option<bool>,
        /// Generate chapters from the video content
        #[arg(long)]
        generate_chapters: Option<bool>,
        /// Generate highlight moments from the video content
        #[arg(long)]
        generate_moments: Option<bool>,
        /// Use a TUS resumable upload (chunked; survives interruptions and
        /// resumes on re-run). Best for large files over flaky links.
        #[arg(long)]
        resumable: bool,
        /// Chunk size in bytes for resumable uploads (default 32 MiB).
        /// Ignored unless --resumable is set.
        #[arg(long, value_name = "BYTES")]
        chunk_size: Option<usize>,
        /// Directory to store resumable-upload session state
        /// (default: a `hoppy-tus` folder in the OS temp directory).
        /// Ignored unless --resumable is set.
        #[arg(long, value_name = "DIR")]
        state_dir: Option<std::path::PathBuf>,
    },
    /// Update video title, collection, or metadata (chapters/moments/meta-tags)
    ///
    /// Chapters, moments, and meta-tags are nested arrays supplied via a JSON
    /// file with `--config-json`. The file may contain any of the keys
    /// `chapters`, `moments`, `metaTags`, e.g.
    /// `{"chapters":[{"title":"Intro","start":0,"end":30}],
    /// "moments":[{"label":"Key point","timestamp":45}],
    /// "metaTags":[{"property":"topic","value":"demo"}]}`.
    Update {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// New title for the video
        #[arg(long)]
        title: Option<String>,
        /// Collection GUID to assign the video to
        #[arg(long)]
        collection_id: Option<String>,
        /// JSON file with nested chapters / moments / metaTags arrays
        #[arg(long, value_name = "FILE")]
        config_json: Option<std::path::PathBuf>,
    },
    /// Fetch (ingest) a video from a remote URL
    Fetch {
        /// Video library ID
        #[arg(long = "id", alias = "library-id", value_name = "ID")]
        library_id: i64,
        /// Public URL to pull the video from
        #[arg(long)]
        url: String,
        /// Title for the created video
        #[arg(long)]
        title: Option<String>,
    },
    /// Delete a video
    Delete {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
    },
    /// Manage video captions
    Caption {
        #[command(subcommand)]
        action: StreamCaptionAction,
    },
    /// Trigger transcription / translation for a video
    Transcribe {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// Force re-transcribe even if captions exist
        #[arg(long)]
        force: bool,
        /// Source language (ISO 639-1, e.g. `en`)
        #[arg(long)]
        language: Option<String>,
        /// Target languages for translation (ISO 639-1, can repeat)
        #[arg(long = "target-language")]
        target_languages: Vec<String>,
        /// Auto-generate title
        #[arg(long)]
        generate_title: bool,
        /// Auto-generate description
        #[arg(long)]
        generate_description: bool,
        /// Auto-generate chapters
        #[arg(long)]
        generate_chapters: bool,
        /// Auto-generate moments
        #[arg(long)]
        generate_moments: bool,
    },
    /// Get the engagement heatmap for a video
    Heatmap {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
    },
    /// Re-encode a video (optionally for a specific codec)
    Reencode {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// Optional output codec (x264, vp9, hevc, av1)
        #[arg(long)]
        codec: Option<String>,
    },
    /// Repackage a video's HLS/DASH manifests
    Repackage {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// Discard previous file versions (default: keep)
        #[arg(long)]
        discard_originals: bool,
    },
    /// Trigger smart-generate (AI title/description/chapters/moments)
    SmartGenerate {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// Language code for AI generation (ISO 639-1, e.g. `en`)
        #[arg(long)]
        language: Option<String>,
        /// Auto-generate a title for the video
        #[arg(long)]
        generate_title: bool,
        /// Auto-generate a description for the video
        #[arg(long)]
        generate_description: bool,
        /// Auto-generate chapter markers for the video
        #[arg(long)]
        generate_chapters: bool,
        /// Auto-generate moment highlights for the video
        #[arg(long)]
        generate_moments: bool,
    },
    /// Set the thumbnail for a video from a URL
    SetThumbnail {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// Public URL of the image to use as the video thumbnail
        #[arg(long)]
        thumbnail_url: String,
    },
    /// Manage video resolutions/encodings
    Resolutions {
        #[command(subcommand)]
        action: StreamResolutionsAction,
    },
    /// Show the storage breakdown for a video
    Storage {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
    },
    /// Fetch the oEmbed representation of a video
    Oembed {
        /// Public direct-play URL of the video
        #[arg(long)]
        url: String,
        /// Video library ID (used to resolve the stream API key)
        #[arg(long = "id", alias = "library-id", value_name = "ID")]
        library_id: i64,
        /// Maximum embed width in pixels
        #[arg(long)]
        max_width: Option<i32>,
        /// Maximum embed height in pixels
        #[arg(long)]
        max_height: Option<i32>,
        /// Signed-URL token (for token-protected libraries)
        #[arg(long)]
        token: Option<String>,
        /// Signed-URL expiry (Unix timestamp)
        #[arg(long)]
        expires: Option<i64>,
    },
    /// Fetch player-facing play data for a video (player URLs, DRM, captions)
    PlayData {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// Signed-URL token (for token-protected libraries)
        #[arg(long)]
        token: Option<String>,
        /// Signed-URL expiry (Unix timestamp)
        #[arg(long)]
        expires: Option<i64>,
    },
    /// Fetch the player-facing play heatmap for a video
    PlayHeatmap {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
    },
}

#[derive(Subcommand)]
pub enum StreamResolutionsAction {
    /// List configured/available resolutions for a video
    List {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
    },
    /// Cleanup video resolutions/files (destructive — confirmation required
    /// unless --yes or the global --dry-run, which also drives this
    /// endpoint's own server-side `?dryRun=true` preview)
    Cleanup {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// Comma-separated list of resolutions to delete (e.g. `720p,480p`)
        #[arg(long)]
        resolutions: Option<String>,
        /// Delete every rendition not in the library's configured resolutions
        #[arg(long)]
        delete_non_configured: bool,
        /// Delete the original uploaded file
        #[arg(long)]
        delete_original: bool,
        /// Delete MP4 fallback files
        #[arg(long)]
        delete_mp4_files: bool,
    },
}

#[derive(Subcommand)]
pub enum StreamCaptionAction {
    /// Add a caption track to a video
    Add {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// BCP 47 language code (e.g. en, de, fr)
        #[arg(long)]
        srclang: String,
        /// Path to SRT subtitle file
        #[arg(long)]
        file: String,
    },
    /// Delete a caption track from a video
    Delete {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Video GUID
        #[arg(long)]
        video_id: String,
        /// BCP 47 language code
        #[arg(long)]
        srclang: String,
    },
}

#[derive(Subcommand)]
pub enum StreamCollectionAction {
    /// List collections in a library
    List {
        /// Video library ID
        #[arg(long = "id", alias = "library-id", value_name = "ID")]
        library_id: i64,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        items_per_page: Option<u32>,
        /// Filter by name
        #[arg(long)]
        search: Option<String>,
        /// Sort order
        #[arg(long)]
        order_by: Option<String>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get a specific collection
    Get {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Collection GUID
        #[arg(long)]
        collection_id: String,
    },
    /// Create a new collection
    Create {
        /// Video library ID
        #[arg(long = "id", alias = "library-id", value_name = "ID")]
        library_id: i64,
        /// Collection name
        #[arg(long)]
        name: String,
    },
    /// Update a collection
    Update {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Collection GUID
        #[arg(long)]
        collection_id: String,
        /// New name for the collection
        #[arg(long)]
        name: Option<String>,
    },
    /// Delete a collection
    Delete {
        /// Video library ID
        #[arg(long)]
        library_id: i64,
        /// Collection GUID
        #[arg(long)]
        collection_id: String,
    },
}

// -- Shield --

#[derive(Subcommand)]
pub enum ShieldAction {
    /// Manage Shield Zones
    Zone {
        #[command(subcommand)]
        action: ShieldZoneAction,
    },
    /// Manage WAF rules
    Waf {
        #[command(subcommand)]
        action: ShieldWafAction,
    },
    /// Manage rate limit rules
    RateLimit {
        #[command(subcommand)]
        action: ShieldRateLimitAction,
    },
    /// Manage access lists
    AccessList {
        #[command(subcommand)]
        action: ShieldAccessListAction,
    },
    /// Manage bot detection
    BotDetection {
        #[command(subcommand)]
        action: ShieldBotDetectionAction,
    },
    /// Manage per-bot / per-category bot categorization actions
    BotCategorization {
        #[command(subcommand)]
        action: ShieldBotCategorizationAction,
    },
    /// Manage custom response pages (block / challenge HTML)
    CustomPage {
        #[command(subcommand)]
        action: ShieldCustomPageAction,
    },
    /// View Shield Zone metrics
    Metrics {
        #[command(subcommand)]
        action: ShieldMetricsAction,
    },
    /// Manage API Guardian (OpenAPI schema enforcement)
    ApiGuardian {
        #[command(subcommand)]
        action: ShieldApiGuardianAction,
    },
    /// Manage upload scanning configuration
    UploadScanning {
        #[command(subcommand)]
        action: ShieldUploadScanningAction,
    },
    /// Retrieve event logs for a Shield Zone
    EventLogs {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Date of logs: ISO 8601 (YYYY-MM-DD) or legacy US format (MM-dd-yyyy)
        #[arg(long)]
        date: String,
        /// Continuation token for the next page (omit for the first page)
        #[arg(long)]
        continuation_token: Option<String>,
        /// Automatically paginate through all available pages
        #[arg(long, default_value_t = false)]
        all: bool,
    },
    /// Get the mapping of Shield Zones to Pull Zones
    PullzoneMapping,
    /// Get DDoS enum mappings (resolves raw-integer DDoS flags to names)
    DdosEnums,
}

#[derive(Subcommand)]
pub enum ShieldBotCategorizationAction {
    /// List bots available for allow/block, grouped by category
    List {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Set (or clear) the action for a single categorised bot
    SetBot {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Bot ID (discover via `shield bot-categorization list`)
        #[arg(long)]
        bot_id: i64,
        /// Action: a name or number (0 = None/clear, 1 = Block, 2 = Allow, 3 = Ignore).
        /// Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action: BotCategorizationAction,
    },
    /// Set (or clear) the action for every bot in a category
    SetCategory {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Category (0 = None, 1 = SEO, 2 = AIScraper, 3 = AITool, 4 = Tool, 5 = Ads, 6 = Preview, 7 = Social, 255 = System)
        #[arg(long)]
        category: i32,
        /// Action: a name or number (0 = None/clear, 1 = Block, 2 = Allow; `Ignore` is
        /// bot-only). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action: BotCategoryAction,
    },
}

#[derive(Subcommand)]
pub enum ShieldCustomPageAction {
    /// Fetch a custom response page's HTML for a Shield Zone
    Get {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Page type (e.g. `block`, `challenge`)
        #[arg(long)]
        page_type: String,
    },
    /// Upload a custom response page's HTML for a Shield Zone
    Upload {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Page type (e.g. `block`, `challenge`)
        #[arg(long)]
        page_type: String,
        /// Path to the HTML file to upload
        #[arg(long, value_name = "FILE")]
        html_file: std::path::PathBuf,
    },
    /// Delete a custom response page for a Shield Zone
    Delete {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Page type (e.g. `block`, `challenge`)
        #[arg(long)]
        page_type: String,
    },
}

#[derive(Subcommand)]
pub enum ShieldMetricsAction {
    /// Get metrics overview for a Shield Zone
    Overview {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get detailed metrics for a Shield Zone (time-series breakdown)
    Detailed {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Start of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        start_date: Option<String>,
        /// End of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        end_date: Option<String>,
        /// Bucket resolution (0–6; higher = coarser buckets)
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=6))]
        resolution: Option<u8>,
    },
    /// Get rate limit metrics for all rules in a Shield Zone
    RateLimits {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get rate limit metrics for a single rule
    RateLimit {
        /// Rate limit rule ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Get WAF rule metrics for a specific rule in a Shield Zone
    WafRule {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// WAF rule ID
        #[arg(long)]
        rule_id: i64,
    },
    /// Get bot detection metrics for a Shield Zone
    BotDetection {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get upload scanning metrics for a Shield Zone
    UploadScanning {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get the monthly overage report for a Shield Zone
    Overages {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Billing year (defaults to the current period)
        #[arg(long)]
        year: Option<i32>,
        /// Billing month, 1-12 (defaults to the current period)
        #[arg(long, value_parser = clap::value_parser!(i32).range(1..=12))]
        month: Option<i32>,
    },
    /// Get aggregate API Guardian metrics for a Shield Zone
    ApiGuardian {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Restrict to a single API Guardian endpoint by its ID
        #[arg(long)]
        endpoint_id: Option<i64>,
    },
}

#[derive(Subcommand)]
pub enum ShieldZoneAction {
    /// List all Shield Zones
    List {
        /// Page number (1-based)
        #[arg(long)]
        page: Option<u32>,
        /// Items per page
        #[arg(long)]
        per_page: Option<u32>,
    },
    /// Get a Shield Zone by ID
    Get {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get a Shield Zone by Pull Zone ID
    GetByPullzone {
        /// Pull zone ID to look up the associated Shield Zone for
        #[arg(long)]
        pull_zone_id: i64,
    },
    /// Create a Shield Zone for a Pull Zone
    Create {
        /// Pull zone ID to attach the new Shield Zone to
        #[arg(long)]
        pull_zone_id: i64,
    },
    /// Update a Shield Zone's configuration
    Update {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Enable or disable WAF
        #[arg(long)]
        waf_enabled: Option<bool>,
        /// WAF execution mode: a name or number (0 = Log, 1 = Block). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        waf_execution_mode: Option<WafExecutionMode>,
        /// DDoS shield sensitivity: a name or number (0 = Off, 1 = Low, 2 = Medium, 3 = High,
        /// 4 = Challenge, 5 = ChallengeInteractive). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        ddos_sensitivity: Option<DdosShieldSensitivity>,
        /// Deprecated and ignored: the Shield API no longer accepts it
        #[arg(long, hide = true)]
        ddos_execution_mode: Option<u8>,
        /// DDoS challenge window duration in seconds
        #[arg(long)]
        ddos_challenge_window: Option<i32>,
        /// Enable or disable learning mode
        #[arg(long)]
        learning_mode: Option<bool>,
        /// Rule IDs to fully disable (repeatable). Replaces the current list.
        /// Discover IDs via `shield waf managed-rules --id <zone>`.
        #[arg(long = "waf-disabled-rule", value_name = "RULE_ID")]
        waf_disabled_rules: Vec<String>,
        /// Rule IDs to run in log-only mode (repeatable). Replaces the current
        /// list. Discover IDs via `shield waf managed-rules --id <zone>`.
        #[arg(long = "waf-log-only-rule", value_name = "RULE_ID")]
        waf_log_only_rules: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum ShieldWafAction {
    /// List available WAF profiles
    Profiles,
    /// List custom WAF rules for a Shield Zone
    ListRules {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Page number (1-based)
        #[arg(long)]
        page: Option<u32>,
        /// Items per page
        #[arg(long)]
        per_page: Option<u32>,
    },
    /// Get a custom WAF rule by ID
    GetRule {
        /// WAF rule ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Add a custom WAF rule
    AddRule {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Rule name
        #[arg(long)]
        name: Option<String>,
        /// Rule description
        #[arg(long)]
        description: Option<String>,
        /// Action type: a name or number (1 = Block, 2 = Log, 3 = Challenge, 4 = Allow, 5 = Bypass). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action_type: WafRuleActionType,
        /// Operator type: a name or number from the shield spec (0 = BEGINSWITH,
        /// 1 = ENDSWITH, 2 = CONTAINS, 3 = CONTAINSWORD, 4 = STRMATCH, 5 = EQ,
        /// 6 = GE, 7 = GT, 8 = LE, 9 = LT, 12 = WITHIN, 13 = IPMATCH, 14 = RX,
        /// 15 = STREQ, 17 = DETECTSQLI, 18 = DETECTXSS). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        operator_type: WafRuleOperatorType,
        /// Severity type: a name or number (0 = NOTICE, 1 = WARNING, 2 = CRITICAL). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        severity_type: WafRuleSeverityType,
        /// Value to match against
        #[arg(long)]
        value: Option<String>,
        /// Transformation type applied before matching (repeatable): a name or number 1-21 (1 = CMDLINE, 2 = COMPRESSWHITESPACE, 3 = CSSDECODE, 4 = HEXENCODE, 5 = HTMLENTITYDECODE, 6 = JSDECODE, 7 = LENGTH, 8 = LOWERCASE, 9 = MD5, 10 = NORMALIZEPATH, 11 = NORMALISEPATH, 12 = NORMALIZEPATHWIN, 13 = NORMALISEPATHWIN, 14 = REMOVECOMMENTS, 15 = REMOVENULLS, 16 = REMOVEWHITESPACE, 17 = REPLACECOMMENTS, 18 = SHA1, 19 = URLDECODE, 20 = URLDECODEUNI, 21 = UTF8TOUNICODE). Names are case-insensitive.
        #[arg(long = "transformation-type", value_name = "NAME|N")]
        transformation_types: Vec<WafRuleTransformationType>,
        /// JSON file supplying the nested `ruleConfiguration` fields
        /// (`variableTypes`, `transformationTypes`, `chainedRuleConditions`).
        /// Merged onto the flag-derived config; flags win on conflict.
        #[arg(long, value_name = "FILE")]
        config_json: Option<std::path::PathBuf>,
    },
    /// Update a custom WAF rule.
    ///
    /// Every field is optional; unspecified fields keep their current value
    /// (the handler reads the rule first, then patches). Pass `--config-json`
    /// to supply the nested `ruleConfiguration` fields.
    UpdateRule {
        /// WAF rule ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Rule name
        #[arg(long)]
        name: Option<String>,
        /// Rule description
        #[arg(long)]
        description: Option<String>,
        /// Action type: a name or number (1 = Block, 2 = Log, 3 = Challenge, 4 = Allow, 5 = Bypass). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action_type: Option<WafRuleActionType>,
        /// Operator type: a name or number from the shield spec (0 = BEGINSWITH,
        /// 1 = ENDSWITH, 2 = CONTAINS, 3 = CONTAINSWORD, 4 = STRMATCH, 5 = EQ,
        /// 6 = GE, 7 = GT, 8 = LE, 9 = LT, 12 = WITHIN, 13 = IPMATCH, 14 = RX,
        /// 15 = STREQ, 17 = DETECTSQLI, 18 = DETECTXSS). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        operator_type: Option<WafRuleOperatorType>,
        /// Severity type: a name or number (0 = NOTICE, 1 = WARNING, 2 = CRITICAL). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        severity_type: Option<WafRuleSeverityType>,
        /// Value to match against
        #[arg(long)]
        value: Option<String>,
        /// Transformation type applied before matching (repeatable): a name or number 1-21 (1 = CMDLINE, 2 = COMPRESSWHITESPACE, 3 = CSSDECODE, 4 = HEXENCODE, 5 = HTMLENTITYDECODE, 6 = JSDECODE, 7 = LENGTH, 8 = LOWERCASE, 9 = MD5, 10 = NORMALIZEPATH, 11 = NORMALISEPATH, 12 = NORMALIZEPATHWIN, 13 = NORMALISEPATHWIN, 14 = REMOVECOMMENTS, 15 = REMOVENULLS, 16 = REMOVEWHITESPACE, 17 = REPLACECOMMENTS, 18 = SHA1, 19 = URLDECODE, 20 = URLDECODEUNI, 21 = UTF8TOUNICODE). Names are case-insensitive.
        /// When supplied, replaces the current transformation list.
        #[arg(long = "transformation-type", value_name = "NAME|N")]
        transformation_types: Vec<WafRuleTransformationType>,
        /// JSON file supplying the nested `ruleConfiguration` fields
        /// (`variableTypes`, `transformationTypes`, `chainedRuleConditions`).
        #[arg(long, value_name = "FILE")]
        config_json: Option<std::path::PathBuf>,
    },
    /// Delete a custom WAF rule
    DeleteRule {
        /// WAF rule ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// List triggered WAF rules for a Shield Zone
    TriggeredRules {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Review/update action for a triggered WAF rule
    ReviewTriggeredRule {
        /// Shield zone ID
        #[arg(long)]
        shield_zone_id: i64,
        /// Rule ID to review
        #[arg(long)]
        rule_id: String,
        /// Review action: a name or number (0 = Ignore, 1 = LogOnly, 2 = DisableRule). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action: ReviewActionType,
    },
    /// Get an AI recommendation for a triggered WAF rule
    RecommendTriggeredRule {
        /// Shield zone ID
        #[arg(long)]
        shield_zone_id: i64,
        /// Rule ID
        #[arg(long)]
        rule_id: String,
    },
    /// Get WAF rules segmented by plan tier
    PlanSegmentation,
    /// Get WAF engine configuration variables
    EngineConfig,
    /// List the managed WAF rules available to a Shield Zone (rule-ID discovery)
    ManagedRules {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get WAF enum mappings (resolves the raw-integer flags to names)
    Enums,
}

#[derive(Subcommand)]
pub enum ShieldApiGuardianAction {
    /// Get the API Guardian configuration for a Shield Zone
    Get {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get the API Guardian enumeration types and their values
    Enums {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Upload a new OpenAPI specification to API Guardian
    Upload {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Path to the OpenAPI specification file
        #[arg(long)]
        spec_file: std::path::PathBuf,
        /// Enforce authorization validation for all endpoints
        #[arg(long)]
        enforce_authorization: Option<bool>,
    },
    /// Update the API Guardian configuration with an updated OpenAPI spec
    Update {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Path to the OpenAPI specification file
        #[arg(long)]
        spec_file: std::path::PathBuf,
        /// Enforce authorization validation for all endpoints
        #[arg(long)]
        enforce_authorization: Option<bool>,
    },
    /// Update an individual API Guardian endpoint configuration
    UpdateEndpoint {
        /// Shield zone ID
        #[arg(long)]
        shield_zone_id: i64,
        /// Endpoint ID
        #[arg(long)]
        endpoint_id: i64,
        /// Enable or disable this endpoint
        #[arg(long)]
        enabled: Option<bool>,
        /// Validate the request body schema
        #[arg(long)]
        validate_request_body_schema: Option<bool>,
        /// Validate the response body schema
        #[arg(long)]
        validate_response_body_schema: Option<bool>,
        /// Validate authorization
        #[arg(long)]
        validate_authorization: Option<bool>,
    },
}

#[derive(Subcommand)]
pub enum ShieldUploadScanningAction {
    /// Get the upload scanning configuration for a Shield Zone
    Get {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Update the upload scanning configuration for a Shield Zone
    Update {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Enable or disable upload scanning
        #[arg(long)]
        enabled: Option<bool>,
        /// Antivirus scanning mode: a name or number (0 = Disabled, 1 = Log, 2 = Block). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        antivirus_mode: Option<UploadScanningScannerMode>,
        /// CSAM scanning mode: a name or number (0 = Disabled, 1 = Log, 2 = Block). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        csam_mode: Option<UploadScanningScannerMode>,
    },
}

#[derive(Subcommand)]
pub enum ShieldRateLimitAction {
    /// List rate limit rules for a Shield Zone
    List {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Page number (1-based)
        #[arg(long)]
        page: Option<u32>,
        /// Items per page
        #[arg(long)]
        per_page: Option<u32>,
    },
    /// Get a rate limit rule by ID
    Get {
        /// Rate limit rule ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Create a rate limit rule
    Create {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Rule name
        #[arg(long)]
        name: Option<String>,
        /// Rule description
        #[arg(long)]
        description: Option<String>,
        /// Action type: a name or number (1 = RateLimit, 2 = Log, 3 = Challenge). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action_type: RateLimitActionType,
        /// Operator type: a name or number from the shield spec (0 = BEGINSWITH,
        /// 1 = ENDSWITH, 2 = CONTAINS, 3 = CONTAINSWORD, 4 = STRMATCH, 5 = EQ,
        /// 6 = GE, 7 = GT, 8 = LE, 9 = LT, 12 = WITHIN, 13 = IPMATCH, 14 = RX,
        /// 15 = STREQ, 17 = DETECTSQLI, 18 = DETECTXSS). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        operator_type: WafRuleOperatorType,
        /// Severity type: a name or number (0 = NOTICE, 1 = WARNING, 2 = CRITICAL). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        severity_type: WafRuleSeverityType,
        /// Value to match against
        #[arg(long)]
        value: Option<String>,
        /// Transformation type applied before matching (repeatable): a name or number 1-21 (1 = CMDLINE, 2 = COMPRESSWHITESPACE, 3 = CSSDECODE, 4 = HEXENCODE, 5 = HTMLENTITYDECODE, 6 = JSDECODE, 7 = LENGTH, 8 = LOWERCASE, 9 = MD5, 10 = NORMALIZEPATH, 11 = NORMALISEPATH, 12 = NORMALIZEPATHWIN, 13 = NORMALISEPATHWIN, 14 = REMOVECOMMENTS, 15 = REMOVENULLS, 16 = REMOVEWHITESPACE, 17 = REPLACECOMMENTS, 18 = SHA1, 19 = URLDECODE, 20 = URLDECODEUNI, 21 = UTF8TOUNICODE). Names are case-insensitive.
        #[arg(long = "transformation-type", value_name = "NAME|N")]
        transformation_types: Vec<WafRuleTransformationType>,
        /// Number of requests before triggering the rule
        #[arg(long)]
        request_count: i32,
        /// Counter key type: a name or number (0 = IP, 1 = Host, 2 = Country, 3 = City, 4 = ASN, 5 = Organization, 6 = JA4, 7 = IP_JA4). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        counter_key_type: RateLimitCounterKey,
        /// Counting timeframe in seconds (1, 10, 60, 300, 900, 3600)
        #[arg(long)]
        timeframe: u16,
        /// Block duration in seconds (30, 60, 300, 900, 1800, 3600)
        #[arg(long)]
        block_time: u16,
        /// JSON file supplying the nested `ruleConfiguration` fields
        /// (`variableTypes`, `transformationTypes`, `chainedRuleConditions`).
        /// Merged onto the flag-derived config; flags win on conflict.
        #[arg(long, value_name = "FILE")]
        config_json: Option<std::path::PathBuf>,
    },
    /// Update a rate limit rule.
    ///
    /// Every field is optional; unspecified fields keep their current value
    /// (the handler reads the rule first, then patches). Pass `--config-json`
    /// to supply the nested `ruleConfiguration` fields.
    Update {
        /// Rate limit rule ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Rule name
        #[arg(long)]
        name: Option<String>,
        /// Rule description
        #[arg(long)]
        description: Option<String>,
        /// Action type: a name or number (1 = RateLimit, 2 = Log, 3 = Challenge). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action_type: Option<RateLimitActionType>,
        /// Operator type: a name or number from the shield spec (0 = BEGINSWITH,
        /// 1 = ENDSWITH, 2 = CONTAINS, 3 = CONTAINSWORD, 4 = STRMATCH, 5 = EQ,
        /// 6 = GE, 7 = GT, 8 = LE, 9 = LT, 12 = WITHIN, 13 = IPMATCH, 14 = RX,
        /// 15 = STREQ, 17 = DETECTSQLI, 18 = DETECTXSS). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        operator_type: Option<WafRuleOperatorType>,
        /// Severity type: a name or number (0 = NOTICE, 1 = WARNING, 2 = CRITICAL). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        severity_type: Option<WafRuleSeverityType>,
        /// Value to match against
        #[arg(long)]
        value: Option<String>,
        /// Transformation type applied before matching (repeatable): a name or number 1-21 (1 = CMDLINE, 2 = COMPRESSWHITESPACE, 3 = CSSDECODE, 4 = HEXENCODE, 5 = HTMLENTITYDECODE, 6 = JSDECODE, 7 = LENGTH, 8 = LOWERCASE, 9 = MD5, 10 = NORMALIZEPATH, 11 = NORMALISEPATH, 12 = NORMALIZEPATHWIN, 13 = NORMALISEPATHWIN, 14 = REMOVECOMMENTS, 15 = REMOVENULLS, 16 = REMOVEWHITESPACE, 17 = REPLACECOMMENTS, 18 = SHA1, 19 = URLDECODE, 20 = URLDECODEUNI, 21 = UTF8TOUNICODE). Names are case-insensitive.
        /// When supplied, replaces the current transformation list.
        #[arg(long = "transformation-type", value_name = "NAME|N")]
        transformation_types: Vec<WafRuleTransformationType>,
        /// Number of requests before triggering the rule
        #[arg(long)]
        request_count: Option<i32>,
        /// Counter key type: a name or number (0 = IP, 1 = Host, 2 = Country, 3 = City, 4 = ASN, 5 = Organization, 6 = JA4, 7 = IP_JA4). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        counter_key_type: Option<RateLimitCounterKey>,
        /// Counting timeframe in seconds (1, 10, 60, 300, 900, 3600)
        #[arg(long)]
        timeframe: Option<u16>,
        /// Block duration in seconds (30, 60, 300, 900, 1800, 3600)
        #[arg(long)]
        block_time: Option<u16>,
        /// JSON file supplying the nested `ruleConfiguration` fields
        /// (`variableTypes`, `transformationTypes`, `chainedRuleConditions`).
        #[arg(long, value_name = "FILE")]
        config_json: Option<std::path::PathBuf>,
    },
    /// Delete a rate limit rule
    Delete {
        /// Rate limit rule ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
}

#[derive(Subcommand)]
pub enum ShieldAccessListAction {
    /// Get all access lists (managed + custom) for a Shield Zone
    List {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Get a custom access list by ID
    Get {
        /// Shield zone ID
        #[arg(long)]
        shield_zone_id: i64,
        /// Access list ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Create a custom access list
    Create {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// List name
        #[arg(long)]
        name: String,
        /// List type: a name or number (0 = IP, 1 = CIDR, 2 = ASN, 3 = Country, 4 = Organization,
        /// 5 = JA4). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        r#type: AccessListType,
        /// List content (newline-separated entries)
        #[arg(long)]
        content: String,
    },
    /// Update a custom access list
    Update {
        /// Shield zone ID
        #[arg(long)]
        shield_zone_id: i64,
        /// Access list ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// List name
        #[arg(long)]
        name: Option<String>,
        /// List content (newline-separated entries)
        #[arg(long)]
        content: Option<String>,
    },
    /// Delete a custom access list
    Delete {
        /// Shield zone ID
        #[arg(long)]
        shield_zone_id: i64,
        /// Access list ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Update access list configuration (enabled/action)
    UpdateConfig {
        /// Shield zone ID
        #[arg(long)]
        shield_zone_id: i64,
        /// Configuration ID
        #[arg(long)]
        configuration_id: i64,
        /// Enable or disable the access list
        #[arg(long)]
        is_enabled: Option<bool>,
        /// Action: a name or number (0 = None, 1 = Allow, 2 = Block, 3 = Challenge, 4 = Log,
        /// 5 = Bypass). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        action: Option<AccessListAction>,
    },
    /// Get the access list enum types and their values for a Shield Zone
    Enums {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
}

#[derive(Subcommand)]
pub enum ShieldBotDetectionAction {
    /// Get bot detection configuration for a Shield Zone
    Get {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
    },
    /// Update bot detection configuration
    Update {
        /// Shield zone ID
        #[arg(long = "id", alias = "shield-zone-id", value_name = "ID")]
        shield_zone_id: i64,
        /// Execution mode: a name or number (0 = LogOnly, 1 = Challenge). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        execution_mode: Option<BotDetectionExecutionMode>,
        /// Request integrity sensitivity: a name or number (0 = Off, 1 = Low, 2 = Medium, 3 = High). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        request_integrity_sensitivity: Option<BotDetectionSensitivity>,
        /// IP address reputation sensitivity: a name or number (0 = Off, 1 = Low, 2 = Medium, 3 = High). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        ip_address_sensitivity: Option<BotDetectionSensitivity>,
        /// Browser fingerprint sensitivity: a name or number (0 = Off, 1 = Low, 2 = Medium, 3 = High). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        fingerprint_sensitivity: Option<BotDetectionSensitivity>,
        /// Browser fingerprint aggression: a name or number (0 = Unknown, 1 = Low, 2 = Medium,
        /// 3 = High, 4 = Custom). Names are case-insensitive.
        #[arg(long, value_name = "NAME|N")]
        fingerprint_aggression: Option<BrowserFingerprintAggression>,
        /// Enable complex browser fingerprinting
        #[arg(long)]
        fingerprint_complex_enabled: Option<bool>,
    },
}

// -- Edge Scripting --

#[derive(Subcommand)]
pub enum ScriptAction {
    /// List edge scripts
    List {
        /// Filter by name
        #[arg(long)]
        search: Option<String>,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<i32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<i32>,
        /// Filter by script type (repeatable; 0 = Standalone, 1 = Middleware)
        #[arg(long = "type", value_name = "N")]
        types: Vec<i32>,
        /// Filter by integration ID
        #[arg(long)]
        integration_id: Option<i64>,
        /// Include each script's linked pull zones in the response
        #[arg(long)]
        include_linked_pullzones: bool,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get an edge script by ID
    Get {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Create a new edge script
    Create {
        /// Display name for the edge script.
        #[arg(long)]
        name: String,
        /// Script type
        #[arg(long, value_enum)]
        script_type: ScriptTypeArg,
        /// Initial source code
        #[arg(long)]
        code: Option<String>,
        /// Create a linked pull zone automatically
        #[arg(long)]
        create_linked_pull_zone: bool,
        /// Name for the linked pull zone
        #[arg(long)]
        linked_pull_zone_name: Option<String>,
    },
    /// Update an edge script
    Update {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// New name for the script
        #[arg(long)]
        name: Option<String>,
        /// Script type
        #[arg(long, value_enum)]
        script_type: Option<ScriptTypeArg>,
    },
    /// Delete an edge script
    Delete {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Also delete linked pull zones
        #[arg(long)]
        delete_linked_pull_zones: bool,
    },
    /// Manage script source code
    Code {
        #[command(subcommand)]
        action: ScriptCodeAction,
    },
    /// Publish a new release of the script
    Publish {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Release note
        #[arg(long)]
        note: Option<String>,
    },
    /// Manage script releases
    Release {
        #[command(subcommand)]
        action: ScriptReleaseAction,
    },
    /// Manage script environment variables
    Variable {
        #[command(subcommand)]
        action: ScriptVariableAction,
    },
    /// Manage script secrets
    Secret {
        #[command(subcommand)]
        action: ScriptSecretAction,
    },
    /// Get script usage statistics
    Statistics {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        date_from: Option<String>,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        date_to: Option<String>,
        /// Return hourly breakdowns
        #[arg(long)]
        hourly: bool,
        /// Include the latest data point even if it falls outside the date range
        #[arg(long)]
        load_latest: bool,
    },
    /// Rotate the deployment key for a script
    RotateDeploymentKey {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
}

#[derive(Subcommand)]
pub enum ScriptCodeAction {
    /// Get the current draft source code
    Get {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Update the draft source code
    Update {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Inline source code
        #[arg(long, conflicts_with = "file")]
        code: Option<String>,
        /// Read source code from a file
        #[arg(long, conflicts_with = "code")]
        file: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ScriptReleaseAction {
    /// List all releases for a script
    List {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<i32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<i32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get the active (live) release for a script
    GetActive {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
}

#[derive(Subcommand)]
pub enum ScriptVariableAction {
    /// List environment variables for a script
    List {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Add an environment variable to a script
    Add {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Variable name
        #[arg(long)]
        name: String,
        /// Mark this variable as required
        #[arg(long)]
        required: bool,
        /// Default value for the variable
        #[arg(long)]
        default_value: Option<String>,
    },
    /// Update an environment variable
    Update {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Variable ID
        #[arg(long)]
        variable_id: i64,
        /// Mark required (true/false)
        #[arg(long)]
        required: Option<bool>,
        /// New default value
        #[arg(long)]
        default_value: Option<String>,
    },
    /// Delete an environment variable
    Delete {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Variable ID
        #[arg(long)]
        variable_id: i64,
    },
    /// Upsert (create or update by name) an environment variable
    Upsert {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Variable name
        #[arg(long)]
        name: String,
        /// Mark this variable as required
        #[arg(long)]
        required: Option<bool>,
        /// Default value for the variable
        #[arg(long)]
        default_value: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ScriptSecretAction {
    /// List secrets for a script
    List {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Add a secret to a script
    Add {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Secret name
        #[arg(long)]
        name: String,
        /// Secret value
        #[arg(long)]
        value: String,
    },
    /// Update a secret's value
    Update {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Secret ID
        #[arg(long)]
        secret_id: i64,
        /// New secret value
        #[arg(long)]
        value: String,
    },
    /// Delete a secret
    Delete {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Secret ID
        #[arg(long)]
        secret_id: i64,
    },
    /// Upsert (create or update by name) a secret
    Upsert {
        /// Script ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// Secret name
        #[arg(long)]
        name: String,
        /// Secret value
        #[arg(long)]
        value: String,
    },
}

// -- Containers --

#[derive(Subcommand)]
pub enum ContainerAction {
    /// Manage applications
    App {
        #[command(subcommand)]
        action: ContainerAppAction,
    },
    /// Manage container templates within an application
    Template {
        #[command(subcommand)]
        action: ContainerTemplateAction,
    },
    /// Manage application endpoints
    Endpoint {
        #[command(subcommand)]
        action: ContainerEndpointAction,
    },
    /// Manage application volumes
    Volume {
        #[command(subcommand)]
        action: ContainerVolumeAction,
    },
    /// Manage container registries
    Registry {
        #[command(subcommand)]
        action: ContainerRegistryAction,
    },
    /// Manage and query regions
    Region {
        #[command(subcommand)]
        action: ContainerRegionAction,
    },
    /// List available nodes
    Node {
        #[command(subcommand)]
        action: ContainerNodeAction,
    },
    /// Manage pods
    Pod {
        #[command(subcommand)]
        action: ContainerPodAction,
    },
    /// Show account limits for Magic Containers
    Limits,
    /// Manage log forwarding configurations
    LogForwarding {
        #[command(subcommand)]
        action: ContainerLogForwardingAction,
    },

    /// Stream live syslog output from a Magic Containers application.
    ///
    /// NOTE: As of 2026-05-15 this command may fail at the log-forwarding-create
    /// step with an empty-body 400 from the bunny.net API. Tracking in
    /// backlog/log-forwarding-create-empty-400.md.
    ///
    /// How it works
    /// ============
    /// hoppy binds a local TCP syslog listener, exposes it via a tunnel so
    /// that Bunny's log-forwarding service can reach it, creates a temporary
    /// log-forwarding configuration for your application, then streams the
    /// incoming syslog messages to your terminal. On Ctrl-C (or any error)
    /// the forwarding configuration is deleted and the tunnel is torn down.
    ///
    /// Bunny delivers logs with a 10–30 s delay after the forwarding
    /// configuration is active — wait a moment before concluding that nothing
    /// is arriving.
    ///
    /// Tunnel options
    /// ==============
    /// • bore (default)   — shells out to the `bore` binary, which opens a
    ///   reverse tunnel through bore.pub.  Install: `cargo install bore-cli`
    ///   or `brew install bore-cli`.
    ///   WARNING: bore.pub is a third-party relay run by the bore project.
    ///   For sensitive logs prefer --tunnel-host or --tunnel none.
    ///
    /// • --tunnel none    — no tunnel is created; hoppy prints the local
    ///   address so you can configure your own ingress (VPN, public IP, etc.).
    ///
    /// • --tunnel-host <host:port>
    ///   You have already opened a tunnel (e.g. `ssh -R 5514:localhost:5514
    ///   user@vps.example.com`) and want hoppy to register that public
    ///   address with Bunny.  Pass the public endpoint as host:port.
    ///
    /// Examples
    /// ========
    ///   # Default — bore tunnel through bore.pub
    ///   hoppy container logs --id my-app-id
    ///
    ///   # No tunnel — use your own ingress
    ///   hoppy container logs --id my-app-id --tunnel none
    ///
    ///   # Pre-established SSH tunnel
    ///   ssh -R 5514:localhost:5514 user@vps.example.com &
    ///   hoppy container logs --id my-app-id --tunnel-host vps.example.com:5514
    Logs {
        /// Container app ID to stream logs from.
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
        /// Tunnel provider.  Use "bore" (default) to expose the local
        /// listener via bore.pub, or "none" if you have your own ingress.
        /// Conflicts with --tunnel-host.
        #[arg(long, default_value = "bore", value_parser = ["bore", "none"], conflicts_with = "tunnel_host")]
        tunnel: String,
        /// Static public endpoint for a pre-established tunnel (host:port).
        /// When set, hoppy registers this address with Bunny and listens
        /// locally.  Conflicts with --tunnel.
        /// Example: --tunnel-host vps.example.com:5514
        #[arg(long, conflicts_with = "tunnel")]
        tunnel_host: Option<String>,
        /// Local TCP port for the syslog listener.  0 = kernel-assigned
        /// (default).
        #[arg(long, default_value_t = 0)]
        local_port: u16,
        /// Overwrite an existing log-forwarding configuration and restore it
        /// on clean exit.
        #[arg(long)]
        replace_existing: bool,
        /// Accept the --follow flag for forward-compatibility (no-op; the
        /// command always follows).
        #[arg(long)]
        follow: bool,
        /// Bore relay server host.  Defaults to bore.pub.  Use this to
        /// point at a self-hosted bore server.
        #[arg(long)]
        bore_server: Option<String>,
    },

    /// Shortcut for `container app list` — mirrors `pull-zone list` etc.
    /// `app` is the canonical subcommand; this alias is provided for symmetry.
    List {
        /// Cursor for the next page
        #[arg(long, conflicts_with = "all")]
        cursor: Option<String>,
        /// Maximum number of results
        #[arg(long, conflicts_with = "all")]
        limit: Option<i32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Shortcut for `container app get`. `app` is the canonical subcommand.
    Get {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Shortcut for `container app delete`. `app` is the canonical subcommand.
    Delete {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Also delete every auto-managed Pull Zone owned by this app.
        #[arg(long, conflicts_with = "no_cascade")]
        cascade: bool,
        /// Delete only the app; print orphan Pull Zone IDs for manual cleanup.
        #[arg(long)]
        no_cascade: bool,
    },
}

#[derive(Subcommand)]
pub enum ContainerAppAction {
    /// List all applications
    List {
        /// Cursor for the next page
        #[arg(long, conflicts_with = "all")]
        cursor: Option<String>,
        /// Maximum number of results
        #[arg(long, conflicts_with = "all")]
        limit: Option<i32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get a specific application
    Get {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Create a new application
    Create {
        /// Application name
        #[arg(long)]
        name: String,
        /// Runtime type (Shared or Reserved)
        #[arg(long)]
        runtime_type: String,
        /// Minimum number of instances
        #[arg(long)]
        min: i32,
        /// Maximum number of instances
        #[arg(long)]
        max: i32,
        /// Region IDs (may be repeated)
        #[arg(long = "region")]
        regions: Vec<String>,
        /// Container image name (e.g. "nginx")
        #[arg(long)]
        image_name: Option<String>,
        /// Container image namespace (e.g. "library")
        #[arg(long)]
        image_namespace: Option<String>,
        /// Container image tag (e.g. "alpine")
        #[arg(long)]
        image_tag: Option<String>,
        /// Container image registry ID (e.g. "1155" for DockerHub)
        #[arg(long)]
        registry_id: Option<String>,
        /// Initial environment variable for the embedded container template
        /// (KEY=VALUE). Repeatable. Requires the image flags above; applied
        /// via a follow-up `template env --replace-all` after creation.
        #[arg(long = "env")]
        env: Vec<String>,
        /// Declare a persistent volume as NAME:SIZE_GB (e.g. `data:10`).
        /// Repeatable. Volumes can only be created here or in `app update` —
        /// mount them with `template add --volume-mount NAME:/path`.
        #[arg(long = "volume", value_name = "NAME:SIZE_GB")]
        volumes: Vec<String>,
        /// Return only `{"id": "..."}` (legacy behaviour). By default the
        /// full application document is returned for `--format json`.
        #[arg(long)]
        minimal: bool,
    },
    /// Update an application
    Update {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// New name
        #[arg(long)]
        name: Option<String>,
        /// New runtime type
        #[arg(long)]
        runtime_type: Option<String>,
        /// New minimum instances
        #[arg(long)]
        min: Option<i32>,
        /// New maximum instances
        #[arg(long)]
        max: Option<i32>,
        /// Declare a persistent volume as NAME:SIZE_GB (e.g. `data:10`).
        /// Repeatable. Sent as the full `volumes` array on PATCH — pass every
        /// volume you want to keep, as omitted volumes may be dropped.
        #[arg(long = "volume", value_name = "NAME:SIZE_GB")]
        volumes: Vec<String>,
    },
    /// Show an application usage summary (raw JSON; schema-less upstream)
    Summary {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Deploy an application
    Deploy {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Undeploy (suspend) an application
    Undeploy {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Restart all pods in an application
    Restart {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Delete an application.
    ///
    /// Refuses by default if the app has auto-managed Pull Zones (created
    /// for CDN endpoints) — pass `--cascade` to also delete them, or
    /// `--no-cascade` to delete only the app and print the orphan IDs.
    Delete {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Also delete every auto-managed Pull Zone owned by this app.
        #[arg(long, conflicts_with = "no_cascade")]
        cascade: bool,
        /// Delete only the app; print the orphan Pull Zone IDs for manual
        /// cleanup. Mutually exclusive with `--cascade`.
        #[arg(long)]
        no_cascade: bool,
    },
    /// Show live overview for an application
    Overview {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Show statistics for an application
    Statistics {
        /// Container app ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Start date (YYYY-MM-DD)
        #[arg(long)]
        from: String,
        /// End date (YYYY-MM-DD)
        #[arg(long)]
        to: Option<String>,
        /// Statistics granularity (Daily, Hourly, Minute)
        #[arg(long)]
        granularity: Option<String>,
    },
    /// Get autoscaling settings for an application
    AutoscalingGet {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
    },
    /// Update autoscaling settings for an application
    AutoscalingUpdate {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
        /// Minimum number of instances
        #[arg(long)]
        min: i32,
        /// Maximum number of instances
        #[arg(long)]
        max: i32,
    },
    /// Get region settings for an application
    RegionSettingsGet {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
    },
    /// Update region settings for an application
    RegionSettingsUpdate {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
        /// Allowed region IDs (may be repeated)
        #[arg(long = "allowed-region")]
        allowed_region_ids: Option<Vec<String>>,
        /// Required region IDs (may be repeated)
        #[arg(long = "required-region")]
        required_region_ids: Option<Vec<String>>,
        /// Maximum number of allowed regions
        #[arg(long)]
        max_allowed_regions: Option<i32>,
    },
}

#[derive(Subcommand)]
pub enum ContainerTemplateAction {
    /// Get a container template
    Get {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Container template ID
        #[arg(long)]
        container_id: String,
    },
    /// Add a container template to an application
    Add {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Container name
        #[arg(long)]
        name: String,
        /// Docker image name
        #[arg(long)]
        image_name: String,
        /// Docker image namespace
        #[arg(long)]
        image_namespace: String,
        /// Docker image tag
        #[arg(long)]
        image_tag: String,
        /// Registry ID
        #[arg(long)]
        registry_id: String,
        /// Pin the image to a content digest (e.g. `sha256:abcd…`)
        #[arg(long)]
        image_digest: Option<String>,
        /// Image pull policy: `Always` or `IfNotPresent`
        #[arg(long)]
        pull_policy: Option<String>,
        /// Entrypoint command (single string form)
        #[arg(long)]
        command: Option<String>,
        /// Entrypoint command as an argv array element. Repeatable — overrides
        /// `--command` when provided.
        #[arg(long = "command-array")]
        command_array: Vec<String>,
        /// Entrypoint arguments (single string form)
        #[arg(long)]
        arguments: Option<String>,
        /// Entrypoint argument as an array element. Repeatable — overrides
        /// `--arguments` when provided.
        #[arg(long = "arguments-array")]
        arguments_array: Vec<String>,
        /// Working directory for the entrypoint
        #[arg(long)]
        working_directory: Option<String>,
        /// Path to a JSON file describing health probes (startup/readiness/
        /// liveness). See `hoppy container template add --help` for the shape.
        #[arg(long = "probes-json", value_name = "FILE")]
        probes_json: Option<String>,
        /// Mount a volume as NAME:MOUNT_PATH (e.g. `data:/var/lib/data`).
        /// Repeatable. The volume must exist (create it via `app create
        /// --volume` or `app update --volume`).
        #[arg(long = "volume-mount", value_name = "NAME:MOUNT_PATH")]
        volume_mounts: Vec<String>,
    },
    /// Update a container template
    Update {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Container template ID
        #[arg(long)]
        container_id: String,
        /// New name
        #[arg(long)]
        name: Option<String>,
        /// New image tag
        #[arg(long)]
        image_tag: Option<String>,
        /// New image name
        #[arg(long)]
        image_name: Option<String>,
        /// New image namespace
        #[arg(long)]
        image_namespace: Option<String>,
        /// New registry ID
        #[arg(long)]
        registry_id: Option<String>,
        /// Pin the image to a content digest (e.g. `sha256:abcd…`)
        #[arg(long)]
        image_digest: Option<String>,
        /// Image pull policy: `Always` or `IfNotPresent`
        #[arg(long)]
        pull_policy: Option<String>,
        /// Entrypoint command (single string form)
        #[arg(long)]
        command: Option<String>,
        /// Entrypoint command as an argv array element. Repeatable — overrides
        /// `--command` when provided.
        #[arg(long = "command-array")]
        command_array: Vec<String>,
        /// Entrypoint arguments (single string form)
        #[arg(long)]
        arguments: Option<String>,
        /// Entrypoint argument as an array element. Repeatable — overrides
        /// `--arguments` when provided.
        #[arg(long = "arguments-array")]
        arguments_array: Vec<String>,
        /// Working directory for the entrypoint
        #[arg(long)]
        working_directory: Option<String>,
        /// Path to a JSON file describing health probes (startup/readiness/
        /// liveness).
        #[arg(long = "probes-json", value_name = "FILE")]
        probes_json: Option<String>,
        /// Mount a volume as NAME:MOUNT_PATH (e.g. `data:/var/lib/data`).
        /// Repeatable. Sent as the full `volumeMounts` array on PATCH.
        #[arg(long = "volume-mount", value_name = "NAME:MOUNT_PATH")]
        volume_mounts: Vec<String>,
    },
    /// Delete a container template
    Delete {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Container template ID
        #[arg(long)]
        container_id: String,
    },
    /// Manage environment variables for a container template.
    ///
    /// By default this command edits the env-var set granularly via
    /// `--add` / `--remove` / `--update`. To replace the whole set, pass
    /// `--replace-all` with one or more `--env KEY=VAL`. To wipe every
    /// var, pass `--clear`. A bare invocation with no flags is rejected
    /// to prevent accidental wipes.
    #[command(long_about = "\
Manage environment variables for a container template.

Granular operations (default — preserve existing vars):
  hoppy container template env --app-id <a> --container-id <c> --add KEY=VAL
  hoppy container template env --app-id <a> --container-id <c> --remove KEY
  hoppy container template env --app-id <a> --container-id <c> --update KEY=VAL

Show current values (redacted by default — use --reveal to see them):
  hoppy container template env --app-id <a> --container-id <c> --list

Destructive operations (require explicit intent):
  --replace-all  with one or more --env KEY=VAL  → replace the whole set
  --clear                                        → wipe every var
")]
    Env {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Container template ID
        #[arg(long)]
        container_id: String,
        /// Add or update an env var (KEY=VALUE). Repeatable. Idempotent —
        /// existing vars not named here are preserved.
        #[arg(long = "add")]
        add: Vec<String>,
        /// Alias of --add (KEY=VALUE). Repeatable.
        #[arg(long = "update")]
        update: Vec<String>,
        /// Remove an env var by name. Repeatable. Missing names are ignored.
        #[arg(long = "remove")]
        remove: Vec<String>,
        /// Replace the entire env-var set. Combine with one or more `--env
        /// KEY=VALUE`. Destructive — drops any var not named here.
        #[arg(long)]
        replace_all: bool,
        /// Wipe every env var. Cannot be combined with --add / --remove /
        /// --update / --replace-all / --env / --list.
        #[arg(long)]
        clear: bool,
        /// List the current env vars (names only by default; values follow
        /// the redaction layer). Cannot be combined with mutating flags.
        #[arg(long)]
        list: bool,
        /// KEY=VALUE pairs (only used with --replace-all).
        #[arg(long = "env")]
        env: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum ContainerEndpointAction {
    /// List endpoints for an application
    List {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
    },
    /// Add an endpoint to an application
    Add {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Container template ID
        #[arg(long)]
        container_id: String,
        /// Display name for the endpoint
        #[arg(long)]
        name: String,
        /// Container port to expose (single mapping). Use `--port-mapping`
        /// instead to declare several mappings on an anycast endpoint.
        #[arg(long, required_unless_present = "port_mappings")]
        container_port: Option<i32>,
        /// Publicly exposed port (pairs with `--container-port`)
        #[arg(long)]
        exposed_port: Option<i32>,
        /// Port mapping as CONTAINER[:EXPOSED[:PROTO,...]] (e.g.
        /// `8080:80:Tcp` or `53::Udp`). Repeatable — anycast endpoints accept
        /// several; CDN accepts exactly one. Protocols: Tcp, Udp, Sctp.
        #[arg(long = "port-mapping", value_name = "CONTAINER[:EXPOSED[:PROTO]]")]
        port_mappings: Vec<String>,
        /// Use CDN endpoint type
        #[arg(long, conflicts_with = "anycast")]
        cdn: bool,
        /// Use Anycast endpoint type
        #[arg(long, conflicts_with = "cdn")]
        anycast: bool,
        /// Enable SSL on a CDN endpoint (default: leave unset)
        #[arg(long)]
        ssl: bool,
        /// Attach the endpoint to an existing Pull Zone by ID (CDN only)
        #[arg(long)]
        pull_zone_id: Option<i32>,
        /// Enable sticky sessions (CDN only). Pair with `--sticky-header`.
        #[arg(long)]
        sticky: bool,
        /// Sticky-session header to hash on (1-3, required when `--sticky`).
        /// Repeatable.
        #[arg(long = "sticky-header")]
        sticky_headers: Vec<String>,
        /// Sticky-session cookie name (CDN only)
        #[arg(long)]
        sticky_cookie: Option<String>,
    },
    /// Update an endpoint
    Update {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Endpoint ID
        #[arg(long)]
        endpoint_id: String,
        /// Display name for the endpoint
        #[arg(long)]
        name: String,
        /// Container port (single mapping). Use `--port-mapping` for several.
        #[arg(long, required_unless_present = "port_mappings")]
        container_port: Option<i32>,
        /// Publicly exposed port (pairs with `--container-port`)
        #[arg(long)]
        exposed_port: Option<i32>,
        /// Port mapping as CONTAINER[:EXPOSED[:PROTO,...]] (e.g.
        /// `8080:80:Tcp`). Repeatable — anycast accepts several, CDN one.
        #[arg(long = "port-mapping", value_name = "CONTAINER[:EXPOSED[:PROTO]]")]
        port_mappings: Vec<String>,
        /// Use CDN endpoint type
        #[arg(long, conflicts_with = "anycast")]
        cdn: bool,
        /// Use Anycast endpoint type
        #[arg(long, conflicts_with = "cdn")]
        anycast: bool,
        /// Enable SSL on a CDN endpoint (default: leave unset)
        #[arg(long)]
        ssl: bool,
        /// Attach the endpoint to an existing Pull Zone by ID (CDN only)
        #[arg(long)]
        pull_zone_id: Option<i32>,
        /// Enable sticky sessions (CDN only). Pair with `--sticky-header`.
        #[arg(long)]
        sticky: bool,
        /// Sticky-session header to hash on (1-3, required when `--sticky`).
        /// Repeatable.
        #[arg(long = "sticky-header")]
        sticky_headers: Vec<String>,
        /// Sticky-session cookie name (CDN only)
        #[arg(long)]
        sticky_cookie: Option<String>,
    },
    /// Delete an endpoint
    Delete {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Endpoint ID
        #[arg(long)]
        endpoint_id: String,
    },
}

#[derive(Subcommand)]
pub enum ContainerVolumeAction {
    /// List volumes for an application
    List {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
    },
    /// Update a volume
    Update {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Volume ID
        #[arg(long)]
        volume_id: String,
        /// New name
        #[arg(long)]
        name: Option<String>,
        /// New size in GB
        #[arg(long)]
        size: Option<i32>,
    },
    /// Detach a volume from all pods
    Detach {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Volume ID
        #[arg(long)]
        volume_id: String,
    },
    /// Delete all instances of a volume
    Delete {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Volume ID
        #[arg(long)]
        volume_id: String,
    },
    /// Delete a single volume instance
    DeleteInstance {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Volume ID
        #[arg(long)]
        volume_id: String,
        /// Instance ID
        #[arg(long)]
        instance_id: String,
    },
}

#[derive(Subcommand)]
pub enum ContainerRegistryAction {
    /// List all container registries
    List,
    /// Get a specific container registry
    Get {
        /// Registry ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// Create a container registry
    Create {
        /// Display name
        #[arg(long)]
        name: String,
        /// Registry type (DockerHub or GitHub)
        #[arg(long)]
        registry_type: Option<String>,
        /// Username for authentication
        #[arg(long)]
        username: Option<String>,
        /// Password for authentication
        #[arg(long)]
        password: Option<String>,
    },
    /// Update a container registry
    Update {
        /// Registry ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
        /// New display name
        #[arg(long)]
        name: String,
        /// New username
        #[arg(long)]
        username: Option<String>,
        /// New password
        #[arg(long)]
        password: Option<String>,
    },
    /// Delete a container registry
    Delete {
        /// Registry ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<i64>,
    },
    /// List container images in a registry
    Images {
        /// Registry ID
        #[arg(long)]
        registry_id: String,
    },
    /// Get the image configuration for a tag (raw JSON; schema-less upstream)
    ImageConfig {
        /// Registry ID
        #[arg(long)]
        registry_id: String,
        /// Image name
        #[arg(long)]
        image_name: String,
        /// Image namespace
        #[arg(long)]
        image_namespace: String,
        /// Image tag
        #[arg(long)]
        tag: String,
    },
    /// List tags for a container image
    ImageTags {
        /// Registry ID
        #[arg(long)]
        registry_id: String,
        /// Image name
        #[arg(long)]
        image_name: String,
        /// Image namespace (e.g. "library" for Docker Hub official images)
        #[arg(long)]
        image_namespace: String,
    },
    /// Get the digest for a container image tag
    ImageDigest {
        /// Registry ID
        #[arg(long)]
        registry_id: String,
        /// Image name
        #[arg(long)]
        image_name: String,
        /// Image namespace
        #[arg(long)]
        image_namespace: String,
        /// Image tag
        #[arg(long)]
        tag: String,
    },
    /// Get configuration suggestions for a container image
    ConfigSuggestions {
        /// Registry ID
        #[arg(long)]
        registry_id: String,
        /// Image name
        #[arg(long)]
        image_name: String,
        /// Image namespace
        #[arg(long)]
        image_namespace: String,
        /// Image tag
        #[arg(long)]
        tag: String,
    },
    /// Search public container images
    SearchPublic {
        /// Registry ID
        #[arg(long)]
        registry_id: String,
        /// Search prefix/query
        #[arg(long)]
        query: String,
        /// Maximum results
        #[arg(long)]
        size: Option<i32>,
        /// Page number
        #[arg(long)]
        page: Option<i32>,
    },
}

#[derive(Subcommand)]
pub enum ContainerRegionAction {
    /// List available regions
    List {
        /// Cursor for the next page
        #[arg(long, conflicts_with = "all")]
        cursor: Option<String>,
        /// Maximum number of results
        #[arg(long, conflicts_with = "all")]
        limit: Option<i32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get the optimal base region
    Optimal,
}

#[derive(Subcommand)]
pub enum ContainerNodeAction {
    /// List available nodes
    List {
        /// Cursor for the next page
        #[arg(long, conflicts_with = "all")]
        cursor: Option<String>,
        /// Maximum number of results
        #[arg(long, conflicts_with = "all")]
        limit: Option<i32>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// List node IP addresses in plain form (`GET /nodes/plain`, raw JSON)
    Ips,
}

#[derive(Subcommand)]
pub enum ContainerPodAction {
    /// Recreate a pod
    Recreate {
        /// Container app ID
        #[arg(long)]
        app_id: String,
        /// Pod ID
        #[arg(long)]
        pod_id: String,
    },
}

#[derive(Subcommand)]
pub enum ContainerLogForwardingAction {
    /// List all log forwarding configurations
    List,
    /// Get log forwarding configuration for an application
    Get {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
    },
    /// Create a log forwarding configuration
    Create {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
        /// Transport type (SyslogUdp or SyslogTcp)
        #[arg(long)]
        forwarding_type: String,
        /// Syslog endpoint host
        #[arg(long)]
        endpoint: String,
        /// Syslog endpoint port
        #[arg(long)]
        port: i32,
        /// Syslog format (SyslogRfc3164 or SyslogRfc5424)
        #[arg(long = "syslog-format")]
        syslog_format: String,
        /// Authentication token. Required: the API rejects tokenless
        /// configurations with an empty 400 even though its spec marks the
        /// field optional (verified live 2026-08-09).
        #[arg(long)]
        token: String,
        /// Enable immediately
        #[arg(long)]
        enabled: bool,
    },
    /// Update a log forwarding configuration
    Update {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
        /// Transport type (SyslogUdp or SyslogTcp)
        #[arg(long)]
        forwarding_type: String,
        /// Syslog endpoint host
        #[arg(long)]
        endpoint: String,
        /// Syslog endpoint port
        #[arg(long)]
        port: i32,
        /// Syslog format (SyslogRfc3164 or SyslogRfc5424)
        #[arg(long = "syslog-format")]
        syslog_format: String,
        /// Authentication token. Required: the API rejects tokenless
        /// configurations with an empty 400 even though its spec marks the
        /// field optional (verified live 2026-08-09).
        #[arg(long)]
        token: String,
        /// Enable the configuration
        #[arg(long)]
        enabled: bool,
    },
    /// Delete a log forwarding configuration
    Delete {
        /// Container app ID
        #[arg(long = "id", alias = "app-id", value_name = "ID")]
        app_id: String,
    },
}

// -- Database (libSQL) --

#[derive(Subcommand)]
pub enum DbAction {
    /// List all databases (v1)
    List {
        /// Filter by group ID
        #[arg(long)]
        group_id: Option<String>,
    },
    /// Get a database (v1)
    Get {
        /// Database ID (db_<ulid>) (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Create a database (v1).
    ///
    /// EXAMPLES:
    ///   hoppy db create --slug my-app --group group_01HX...
    ///
    /// Slug must be lowercase, start with a letter, max 16 chars
    /// (`^[a-z][a-z0-9-]{0,15}$`). Longer slugs return "Internal error"
    /// upstream (measured live 2026-08-13) — hoppy validates locally before
    /// hitting the API.
    Create {
        /// Database slug (lowercase, max 16 chars, see --help)
        #[arg(
            long,
            long_help = "Database slug — must match `^[a-z][a-z0-9-]{0,15}$`. \
The bunny API returns an upstream 500 'Internal error' on longer slugs \
(measured live 2026-08-13: 16 chars OK, 17+ fails). \
Hoppy validates locally before the API call."
        )]
        slug: String,
        /// Database group ID (group_<ulid>) to create the DB in
        #[arg(long)]
        group: String,
    },
    /// Delete a database (v1)
    Delete {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Fork a database into a new slug (preview)
    Fork {
        /// Source database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// New slug for the fork (same constraints as `db create --slug`,
        /// max 16 chars — see `hoppy db create --help`)
        #[arg(long)]
        target: String,
        /// Point-in-time to fork from (RFC 3339 date-time, e.g.
        /// 2026-07-10T12:00:00Z). Required by the API for a point-in-time fork.
        /// The fork always lands in the source database's group — the API has
        /// no destination-group control.
        #[arg(long)]
        date: String,
    },
    /// Destructive: restore a database to a previous generation (preview)
    Restore {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Generation UUID to restore (see `db versions`)
        #[arg(long)]
        version: String,
    },
    /// List database generation versions (preview)
    Versions {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Limit the number of generations returned
        #[arg(long)]
        limit: Option<u64>,
        /// Only list generations older than this timestamp (RFC 3339 / ISO 8601)
        #[arg(long)]
        older_than: Option<String>,
        /// Only list generations newer than this timestamp (RFC 3339 / ISO 8601)
        #[arg(long)]
        newer_than: Option<String>,
    },
    /// Ping a database with `SELECT 1` via its libSQL data plane.
    ///
    /// EXAMPLES:
    ///   # Mints a short-lived read-only token automatically
    ///   hoppy db ping --id db_01HX...
    ///
    ///   # Provide a JWT instead of minting one
    ///   hoppy db ping --id db_01HX... --token-file ~/.bunny/db.jwt
    Ping {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// File containing a libSQL JWT (skips the implicit token mint)
        #[arg(long, value_name = "PATH")]
        token_file: Option<String>,
    },
    /// Get statistics for a database (v2)
    Statistics {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Start of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        from: String,
        /// End of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        to: String,
    },
    /// Get aggregated usage for a database (v2)
    Usage {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Start of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        from: String,
        /// End of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        to: String,
    },
    /// Get account-level active database usage (v2)
    ActiveUsage,
    /// Get live metrics for one or more databases
    Live {
        /// Database IDs (repeatable)
        #[arg(long = "id", value_name = "DB_ID")]
        ids: Vec<String>,
    },
    /// v2 endpoints (gated; some are broken upstream)
    V2 {
        #[command(subcommand)]
        action: DbV2Action,
    },
    /// Manage database groups
    Group {
        #[command(subcommand)]
        action: DbGroupAction,
    },
    /// Manage database auth tokens
    Token {
        #[command(subcommand)]
        action: DbTokenAction,
    },
    /// Manage / inspect bunny database config (regions, limits, optimal)
    Config {
        #[command(subcommand)]
        action: DbConfigAction,
    },
}

#[derive(Subcommand)]
pub enum DbV2Action {
    /// List databases (v2)
    List {
        /// Page number (1-based)
        #[arg(long, conflicts_with = "all")]
        page: Option<u32>,
        /// Items per page
        #[arg(long, conflicts_with = "all")]
        per_page: Option<u32>,
        /// Filter by name
        #[arg(long)]
        search: Option<String>,
        /// Automatically paginate through all available pages
        #[arg(long)]
        all: bool,
    },
    /// Get a database (v2)
    Get {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Create a database (v2). NOTE: returns 500 upstream as of 2026-05-05.
    ///
    /// long_help: storage-region uses flat regions (eu-west-1, us-east-1).
    /// primary-region/replicas-region use compute codes (DE, FR, AMS, …).
    Create {
        /// Display name for the database.
        #[arg(long)]
        name: String,
        /// Storage region, e.g. `eu-west-1` (see `db config show`)
        #[arg(long)]
        storage_region: String,
        /// Primary region (compute code, repeatable). Examples: DE, FR, AMS.
        #[arg(long = "primary-region", value_name = "REGION")]
        primary_regions: Vec<String>,
        /// Replica region (compute code, repeatable). Examples: UK, NY.
        #[arg(long = "replicas-region", value_name = "REGION")]
        replicas_regions: Vec<String>,
    },
    /// Update a database (v2).
    ///
    /// long_help: primary-region/replicas-region use compute codes (DE, FR,
    /// AMS, …). Supplying either flag replaces that whole region list; omit
    /// both to change nothing.
    Update {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Primary region (compute code, repeatable). Replaces the list.
        #[arg(long = "primary-region", value_name = "REGION")]
        primary_regions: Vec<String>,
        /// Replica region (compute code, repeatable). Replaces the list.
        #[arg(long = "replicas-region", value_name = "REGION")]
        replicas_regions: Vec<String>,
    },
    /// Delete a database (v2)
    Delete {
        /// Database ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
}

#[derive(Subcommand)]
pub enum DbGroupAction {
    /// List database groups
    List {
        /// Filter by name
        #[arg(long)]
        search: Option<String>,
    },
    /// Get a database group
    Get {
        /// Database group ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Create a database group.
    ///
    /// long_help: storage-region uses flat regions (eu-west-1, us-east-1).
    /// primary-region/replicas-region use compute codes (DE, FR, AMS, UK, …).
    /// hoppy validates all three, case-sensitively, against the live
    /// vocabulary from `GET /v1/config` before sending the create request —
    /// an unknown or wrongly-cased value fails locally with the valid list
    /// (and a did-you-mean on casing-only mismatches) instead of an upstream
    /// JSON-schema dump or a 500.
    Create {
        /// Display name (max 64 chars)
        #[arg(long)]
        display_name: String,
        /// Storage region — flat id, e.g. `eu-west-1`, `us-east-1`, `sg-1`.
        /// Validated against `hoppy db config show` (Storage regions) before
        /// the request is sent.
        #[arg(long)]
        storage_region: String,
        /// Primary region — compute code (repeatable). Examples: DE, FR,
        /// AMS. Validated against `hoppy db config show` (Primary regions)
        /// before the request is sent.
        #[arg(long = "primary-region", value_name = "REGION")]
        primary_regions: Vec<String>,
        /// Replica region — compute code (repeatable). Examples: UK, NY.
        /// Validated against `hoppy db config show` (Replica regions)
        /// before the request is sent.
        #[arg(long = "replicas-region", value_name = "REGION")]
        replicas_regions: Vec<String>,
    },
    /// Update a database group.
    ///
    /// long_help: display-name renames the group. primary-region/replicas-region
    /// use compute codes (DE, FR, AMS, …); supplying either flag replaces that
    /// whole region list. Omit all three flags to change nothing.
    Update {
        /// Database group ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// New display name (max 64 chars)
        #[arg(long)]
        display_name: Option<String>,
        /// Primary region (compute code, repeatable). Replaces the list.
        #[arg(long = "primary-region", value_name = "REGION")]
        primary_regions: Vec<String>,
        /// Replica region (compute code, repeatable). Replaces the list.
        #[arg(long = "replicas-region", value_name = "REGION")]
        replicas_regions: Vec<String>,
    },
    /// Delete a database group
    Delete {
        /// Database group ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
    /// Get statistics for a database group
    Stats {
        /// Database group ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Start of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        from: String,
        /// End of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        to: String,
    },
    /// Get aggregated usage for a database group
    Usage {
        /// Database group ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Start of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        from: String,
        /// End of the time window (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ)
        #[arg(long)]
        to: String,
    },
    /// Get live metrics for one or more groups
    Live {
        /// Database group IDs to fetch live metrics for (repeatable)
        #[arg(long = "id", value_name = "GROUP_ID")]
        ids: Vec<String>,
    },
    /// Generate a new auth token for a whole group
    GenerateKeys {
        /// Database group ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
        /// Token scope: full-access (default) or read-only
        #[arg(long, value_enum, default_value_t = TokenAuthorization::FullAccess)]
        authorization: TokenAuthorization,
        /// Optional expiry timestamp (RFC 3339)
        #[arg(long)]
        expires_at: Option<String>,
    },
    /// Invalidate every auth token for a group
    InvalidateKeys {
        /// Database group ID (positional or `--id`)
        #[command(flatten)]
        id: IdArg<String>,
    },
}

#[derive(Subcommand)]
pub enum DbTokenAction {
    /// Mint a JWT for a database (v1).
    ///
    /// EXAMPLES:
    ///   hoppy db token mint --db-id db_01HX... --authorization full-access
    ///   hoppy db token mint --db-id db_01HX... --authorization read-only --expires-at 2026-12-31T23:59:59Z
    ///
    /// By default the JWT is redacted in the output (length + scope only).
    /// Pass `--reveal` (the global flag) to print the raw token.
    Mint {
        /// Database ID (db_<ulid>)
        #[arg(long)]
        db_id: String,
        /// Token scope: full-access or read-only
        #[arg(long, value_enum, default_value_t = TokenAuthorization::FullAccess)]
        authorization: TokenAuthorization,
        /// Optional expiry timestamp (RFC 3339)
        #[arg(long)]
        expires_at: Option<String>,
    },
    /// Invalidate every auth token for a database (v1)
    Invalidate {
        /// Database ID (db_<ulid>)
        #[arg(long)]
        db_id: String,
    },
    /// Mint a JWT for a database (v2)
    GenerateV2 {
        /// Database ID (db_<ulid>)
        #[arg(long)]
        db_id: String,
        /// Token scope: full-access or read-only
        #[arg(long, value_enum, default_value_t = TokenAuthorization::FullAccess)]
        authorization: TokenAuthorization,
        /// Optional expiry timestamp (RFC 3339)
        #[arg(long)]
        expires_at: Option<String>,
    },
    /// Revoke every auth token for a database (v2)
    RevokeV2 {
        /// Database ID (db_<ulid>)
        #[arg(long)]
        db_id: String,
    },
}

#[derive(Subcommand)]
pub enum DbConfigAction {
    /// Show available storage and compute regions
    Show,
    /// Show account database limits
    Limits,
    /// Get the optimal multi-region recommendation for the user
    Optimal {
        /// CDN server token (required by the API; without it the endpoint
        /// returns HTTP 400)
        #[arg(long)]
        cdn_server_token: String,
    },
    /// Get the optimal single-region recommendation for the user
    OptimalSingle {
        /// CDN server token (required by the API; without it the endpoint
        /// returns HTTP 400)
        #[arg(long)]
        cdn_server_token: String,
    },
}

/// Token scope for `db token mint` and `db group generate-keys`.
#[derive(Copy, Clone, ValueEnum)]
pub enum TokenAuthorization {
    /// Full read+write access (`full-access` over the wire).
    FullAccess,
    /// Read-only access (`read-only` over the wire).
    ReadOnly,
}

impl From<TokenAuthorization> for bunny_net_api::database::types::Authorization {
    fn from(t: TokenAuthorization) -> Self {
        match t {
            TokenAuthorization::FullAccess => Self::FullAccess,
            TokenAuthorization::ReadOnly => Self::ReadOnly,
        }
    }
}

#[cfg(test)]
mod cli_parse_tests {
    use super::{Cli, argv_for_bare_invocation};
    use clap::error::ErrorKind;
    use clap::{CommandFactory, Parser};
    use std::ffi::OsString;

    /// Catches positional-ordering and duplicate-arg-id mistakes across the
    /// whole command tree (including every `IdArg` use).
    #[test]
    fn command_tree_passes_clap_debug_asserts() {
        Cli::command().debug_assert();
    }

    #[test]
    fn bare_invocation_becomes_short_help() {
        let argv = argv_for_bare_invocation(vec![OsString::from("hoppy")]);
        assert_eq!(argv, [OsString::from("hoppy"), OsString::from("-h")]);
        let err = Cli::try_parse_from(argv).err().map(|e| e.kind());
        assert_eq!(err, Some(ErrorKind::DisplayHelp));
        assert_eq!(
            argv_for_bare_invocation(Vec::new()),
            [OsString::from("hoppy"), OsString::from("-h")]
        );
    }

    #[test]
    fn non_bare_invocations_are_left_alone() {
        for args in [
            &["hoppy", "dns"][..],
            &["hoppy", "--debug"],
            &["hoppy", "no-such-command"],
        ] {
            let argv: Vec<OsString> = args.iter().map(OsString::from).collect();
            assert_eq!(argv_for_bare_invocation(argv.clone()), argv);
            assert!(
                Cli::try_parse_from(argv).is_err(),
                "{args:?} must not parse"
            );
        }
    }

    #[test]
    fn id_arg_accepts_positional_and_flag_but_not_both_or_neither() {
        assert!(Cli::try_parse_from(["hoppy", "pull-zone", "get", "42"]).is_ok());
        assert!(Cli::try_parse_from(["hoppy", "pull-zone", "get", "--id", "42"]).is_ok());
        assert!(Cli::try_parse_from(["hoppy", "pull-zone", "get", "42", "--id", "42"]).is_err());
        assert!(Cli::try_parse_from(["hoppy", "pull-zone", "get"]).is_err());
        assert!(Cli::try_parse_from(["hoppy", "pull-zone", "get", "abc"]).is_err());
        assert!(Cli::try_parse_from(["hoppy", "pull-zone", "delete", "42"]).is_ok());
        assert!(Cli::try_parse_from(["hoppy", "container", "get", "appid"]).is_ok());
    }

    /// Regression test: `container logs` must parse without panicking.
    /// Previously crashed with "Mismatch between definition and access of 'format'"
    /// because the subcommand defined its own `--format` conflicting with the
    /// global flag.
    #[test]
    fn container_logs_parses_without_panic() {
        let result = Cli::try_parse_from(["hoppy", "container", "logs", "--app-id", "test-app-id"]);
        assert!(result.is_ok(), "CLI parse failed: {:?}", result.err());
    }

    #[test]
    fn version_string_full() {
        assert_eq!(
            super::format_version("0.3.0", "abc123def456", "2026-05-26"),
            "0.3.0 (abc123def456 2026-05-26)"
        );
    }

    #[test]
    fn version_string_bare_when_no_sha() {
        // Mirrors `CARGO_HOPPY_FORCE_NO_GIT=1`: build script emits empty
        // values, so `-V` falls back to the bare CARGO_PKG_VERSION.
        assert_eq!(super::format_version("0.3.0", "", ""), "0.3.0");
        assert_eq!(super::format_version("0.3.0", "", "2026-05-26"), "0.3.0");
    }

    #[test]
    fn version_string_sha_only_no_date() {
        // Mirrors a crates.io tarball build: `.cargo_vcs_info.json` supplies
        // the SHA but records no commit date.
        assert_eq!(
            super::format_version("0.3.0", "abc123def456", ""),
            "0.3.0 (abc123def456)"
        );
    }

    #[test]
    fn version_string_dirty_suffix_preserved() {
        assert_eq!(
            super::format_version("0.3.0", "abc123def456+dirty", "2026-05-26"),
            "0.3.0 (abc123def456+dirty 2026-05-26)"
        );
    }

    #[test]
    fn no_hints_flag_parses() {
        let result = Cli::try_parse_from(["hoppy", "--no-hints", "pull-zone", "list"]);
        assert!(result.is_ok(), "CLI parse failed: {:?}", result.err());
        assert!(result.unwrap().no_hints);
    }

    #[test]
    fn looks_like_negative_number_basic() {
        assert!(super::looks_like_negative_number("-1"));
        assert!(super::looks_like_negative_number("-12"));
        assert!(super::looks_like_negative_number("-1.5"));
        assert!(super::looks_like_negative_number("-.5"));
        assert!(super::looks_like_negative_number("-1e3"));
        assert!(!super::looks_like_negative_number("-"));
        assert!(!super::looks_like_negative_number("-x"));
        assert!(!super::looks_like_negative_number("--min"));
        assert!(!super::looks_like_negative_number("1"));
        assert!(!super::looks_like_negative_number(""));
    }

    #[test]
    fn preceding_long_flag_finds_min() {
        let argv = vec![
            "hoppy".to_string(),
            "container".to_string(),
            "app".to_string(),
            "create".to_string(),
            "--min".to_string(),
            "-1".to_string(),
        ];
        assert_eq!(
            super::preceding_long_flag(&argv, "-1"),
            Some("min".to_string())
        );
    }

    #[test]
    fn preceding_long_flag_skips_short_flag() {
        let argv = vec!["hoppy".to_string(), "-x".to_string(), "-1".to_string()];
        assert_eq!(super::preceding_long_flag(&argv, "-1"), None);
    }

    #[test]
    fn rewrite_negative_value_error_targets_unknown_argument() {
        let result = Cli::try_parse_from([
            "hoppy",
            "container",
            "app",
            "create",
            "--name",
            "x",
            "--runtime-type",
            "shared",
            "--min",
            "-1",
            "--max",
            "1",
        ]);
        let err = match result {
            Ok(_) => panic!("expected parse error for --min -1"),
            Err(e) => e,
        };
        let argv: Vec<String> = vec![
            "hoppy".into(),
            "container".into(),
            "app".into(),
            "create".into(),
            "--name".into(),
            "x".into(),
            "--runtime-type".into(),
            "shared".into(),
            "--min".into(),
            "-1".into(),
            "--max".into(),
            "1".into(),
        ];
        let rendered = super::rewrite_negative_value_error(&err, &argv)
            .expect("expected a friendlier hint to be produced");
        assert!(rendered.contains("'-1'"), "rendered: {rendered}");
        assert!(rendered.contains("--min"), "rendered: {rendered}");
        assert!(rendered.contains("--min=-1"), "rendered: {rendered}");
    }

    #[test]
    fn rewrite_negative_value_error_eq_form_is_accepted() {
        // The `=` form sidesteps clap's short-flag parsing, so parse succeeds
        // and there is no error to rewrite. This locks the documented
        // workaround into the test suite.
        let result = Cli::try_parse_from([
            "hoppy",
            "container",
            "app",
            "create",
            "--name",
            "x",
            "--runtime-type",
            "shared",
            "--min=-1",
            "--max",
            "1",
        ]);
        // Parse succeeds even though -1 is out of the domain (we deliberately
        // do not validate range here — handler-level validation is out of
        // scope for this iteration).
        assert!(result.is_ok(), "parse should succeed for --min=-1");
    }

    #[test]
    fn container_logs_with_global_format_json() {
        let result = Cli::try_parse_from([
            "hoppy",
            "--format",
            "json",
            "container",
            "logs",
            "--app-id",
            "test-app-id",
        ]);
        assert!(result.is_ok(), "CLI parse failed: {:?}", result.err());
    }

    /// The hand-written `--operator-type` help text must list every spec
    /// operator exactly as `WafRuleOperatorType::NAMES` does.
    #[test]
    fn operator_type_help_lists_every_spec_operator() {
        use bunny_net_api::shield::types::WafRuleOperatorType;

        let cmd = Cli::command();
        let waf = cmd
            .find_subcommand("shield")
            .and_then(|c| c.find_subcommand("waf"))
            .expect("shield waf");
        let rate = cmd
            .find_subcommand("shield")
            .and_then(|c| c.find_subcommand("rate-limit"))
            .expect("shield rate-limit");
        for (parent, name) in [
            (waf, "add-rule"),
            (waf, "update-rule"),
            (rate, "create"),
            (rate, "update"),
        ] {
            let sub = parent.find_subcommand(name).expect(name);
            let arg = sub
                .get_arguments()
                .find(|a| a.get_id() == "operator_type")
                .expect("operator_type arg");
            let help = arg.get_help().expect("help").to_string();
            let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
            for (op, spec_name) in WafRuleOperatorType::NAMES {
                let needle = format!("{} = {spec_name}", op.to_repr());
                assert!(help.contains(&needle), "{name}: help lacks `{needle}`");
            }
        }
    }

    /// Every Shield enum flag's hand-written help must list each `N = Name`
    /// pair of the enum's `NAMES` table (the spec labels), so help text cannot
    /// drift from the library again (iter-90).
    #[test]
    fn shield_enum_flag_help_lists_every_spec_name() {
        use bunny_net_api::shield::types::{
            AccessListAction, AccessListType, BotCategorizationAction, BotCategoryAction,
            BotDetectionExecutionMode, BotDetectionSensitivity, BrowserFingerprintAggression,
            DdosShieldSensitivity, RateLimitActionType, RateLimitCounterKey, ReviewActionType,
            UploadScanningScannerMode, WafExecutionMode, WafRuleActionType, WafRuleSeverityType,
            WafRuleTransformationType,
        };

        fn pairs<T: Copy>(
            names: &[(T, &'static str)],
            repr: impl Fn(T) -> u8,
        ) -> Vec<(u8, &'static str)> {
            names.iter().map(|(v, n)| (repr(*v), *n)).collect()
        }

        // (command path, argument id, expected pairs)
        type Row<'a> = (Vec<&'a str>, &'a str, Vec<(u8, &'a str)>);
        let table: Vec<Row> = vec![
            (
                vec!["zone", "update"],
                "waf_execution_mode",
                pairs(WafExecutionMode::NAMES, WafExecutionMode::to_repr),
            ),
            (
                vec!["zone", "update"],
                "ddos_sensitivity",
                pairs(DdosShieldSensitivity::NAMES, DdosShieldSensitivity::to_repr),
            ),
            (
                vec!["waf", "add-rule"],
                "action_type",
                pairs(WafRuleActionType::NAMES, WafRuleActionType::to_repr),
            ),
            (
                vec!["waf", "update-rule"],
                "action_type",
                pairs(WafRuleActionType::NAMES, WafRuleActionType::to_repr),
            ),
            (
                vec!["waf", "add-rule"],
                "severity_type",
                pairs(WafRuleSeverityType::NAMES, WafRuleSeverityType::to_repr),
            ),
            (
                vec!["waf", "update-rule"],
                "severity_type",
                pairs(WafRuleSeverityType::NAMES, WafRuleSeverityType::to_repr),
            ),
            (
                vec!["waf", "add-rule"],
                "transformation_types",
                pairs(
                    WafRuleTransformationType::NAMES,
                    WafRuleTransformationType::to_repr,
                ),
            ),
            (
                vec!["waf", "update-rule"],
                "transformation_types",
                pairs(
                    WafRuleTransformationType::NAMES,
                    WafRuleTransformationType::to_repr,
                ),
            ),
            (
                vec!["waf", "review-triggered-rule"],
                "action",
                pairs(ReviewActionType::NAMES, ReviewActionType::to_repr),
            ),
            (
                vec!["rate-limit", "create"],
                "action_type",
                pairs(RateLimitActionType::NAMES, RateLimitActionType::to_repr),
            ),
            (
                vec!["rate-limit", "update"],
                "action_type",
                pairs(RateLimitActionType::NAMES, RateLimitActionType::to_repr),
            ),
            (
                vec!["rate-limit", "create"],
                "severity_type",
                pairs(WafRuleSeverityType::NAMES, WafRuleSeverityType::to_repr),
            ),
            (
                vec!["rate-limit", "update"],
                "severity_type",
                pairs(WafRuleSeverityType::NAMES, WafRuleSeverityType::to_repr),
            ),
            (
                vec!["rate-limit", "create"],
                "transformation_types",
                pairs(
                    WafRuleTransformationType::NAMES,
                    WafRuleTransformationType::to_repr,
                ),
            ),
            (
                vec!["rate-limit", "update"],
                "transformation_types",
                pairs(
                    WafRuleTransformationType::NAMES,
                    WafRuleTransformationType::to_repr,
                ),
            ),
            (
                vec!["bot-categorization", "set-bot"],
                "action",
                pairs(
                    BotCategorizationAction::NAMES,
                    BotCategorizationAction::to_repr,
                ),
            ),
            (
                vec!["bot-categorization", "set-category"],
                "action",
                pairs(BotCategoryAction::NAMES, BotCategoryAction::to_repr),
            ),
            (
                vec!["rate-limit", "create"],
                "counter_key_type",
                pairs(RateLimitCounterKey::NAMES, RateLimitCounterKey::to_repr),
            ),
            (
                vec!["rate-limit", "update"],
                "counter_key_type",
                pairs(RateLimitCounterKey::NAMES, RateLimitCounterKey::to_repr),
            ),
            (
                vec!["access-list", "create"],
                "type",
                pairs(AccessListType::NAMES, AccessListType::to_repr),
            ),
            (
                vec!["access-list", "update-config"],
                "action",
                pairs(AccessListAction::NAMES, AccessListAction::to_repr),
            ),
            (
                vec!["bot-detection", "update"],
                "execution_mode",
                pairs(
                    BotDetectionExecutionMode::NAMES,
                    BotDetectionExecutionMode::to_repr,
                ),
            ),
            (
                vec!["bot-detection", "update"],
                "request_integrity_sensitivity",
                pairs(
                    BotDetectionSensitivity::NAMES,
                    BotDetectionSensitivity::to_repr,
                ),
            ),
            (
                vec!["bot-detection", "update"],
                "ip_address_sensitivity",
                pairs(
                    BotDetectionSensitivity::NAMES,
                    BotDetectionSensitivity::to_repr,
                ),
            ),
            (
                vec!["bot-detection", "update"],
                "fingerprint_sensitivity",
                pairs(
                    BotDetectionSensitivity::NAMES,
                    BotDetectionSensitivity::to_repr,
                ),
            ),
            (
                vec!["bot-detection", "update"],
                "fingerprint_aggression",
                pairs(
                    BrowserFingerprintAggression::NAMES,
                    BrowserFingerprintAggression::to_repr,
                ),
            ),
            (
                vec!["upload-scanning", "update"],
                "antivirus_mode",
                pairs(
                    UploadScanningScannerMode::NAMES,
                    UploadScanningScannerMode::to_repr,
                ),
            ),
            (
                vec!["upload-scanning", "update"],
                "csam_mode",
                pairs(
                    UploadScanningScannerMode::NAMES,
                    UploadScanningScannerMode::to_repr,
                ),
            ),
        ];

        let cmd = Cli::command();
        let shield = cmd.find_subcommand("shield").expect("shield");
        for (path, arg_id, expected) in table {
            let mut sub = shield;
            for part in &path {
                sub = sub.find_subcommand(part).expect(part);
            }
            let arg = sub
                .get_arguments()
                .find(|a| a.get_id() == arg_id)
                .unwrap_or_else(|| panic!("{path:?}: no arg {arg_id}"));
            let help = arg.get_help().expect("help").to_string();
            let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
            for (n, name) in expected {
                let needle = format!("{n} = {name}");
                assert!(
                    help.contains(&needle),
                    "{path:?} --{arg_id}: help lacks `{needle}`: {help}"
                );
            }
        }
    }

    /// Spec names and numbers both work on the command line; the labels of
    /// the old (wrong) tables must not, because they would silently mean a
    /// different number now.
    #[test]
    fn shield_enum_flags_accept_names_and_numbers_but_not_old_labels() {
        let parse = |args: &[&str]| {
            let mut full = vec!["hoppy", "shield", "access-list", "update-config"];
            full.extend_from_slice(&["--shield-zone-id", "1", "--configuration-id", "2"]);
            full.extend_from_slice(args);
            Cli::try_parse_from(full)
        };
        assert!(parse(&["--action", "block"]).is_ok());
        assert!(parse(&["--action", "Allow"]).is_ok());
        assert!(parse(&["--action", "2"]).is_ok());
        for old in ["noaction", "logonly", "challengeinterstitial", "6"] {
            assert!(parse(&["--action", old]).is_err(), "{old}");
        }
    }
}
