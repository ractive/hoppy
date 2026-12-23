use std::io::{self, BufRead, Write};

use crate::date;
use anyhow::{Context as _, Result, bail};
use bunny_net_api::database::DatabaseClient;
use bunny_net_api::database::types::{
    Authorization, Config, CreateDatabase, Database, GenerateToken, Limits, PingResult, Region,
    StorageRegion, UpdateDatabase,
};
use bunny_net_api::database::v1::{
    CreateDatabaseGroupPayload, CreateDatabasePayload, DatabaseGroup, ForkDatabasePayload,
    GenerateTokenDatabaseGroupPayload, ListVersionsDatabasePayload, RestoreVersionDatabasePayload,
    UpdateDatabaseGroupPayload,
};

use crate::auth;
use crate::cli::{
    DbAction, DbConfigAction, DbGroupAction, DbTokenAction, OutputFormat, TokenAuthorization,
};
use crate::output::{self, PaginatedListJson};
use crate::redact::{RedactConfig, placeholder};

/// Longest name the API takes.
const NAME_MAX_LEN: usize = 16;

/// Check a database name before the request: v1 (`db fork`, `db create
/// --group`) answers a bad one with a bare "Internal error".
fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("name must not be empty");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        bail!("name may only contain lowercase letters, digits and '-'");
    }
    if name.len() > NAME_MAX_LEN {
        bail!(
            "name too long ({} characters, max {NAME_MAX_LEN})",
            name.len()
        );
    }
    Ok(())
}

/// Validate `provided` region values against the live `valid` vocabulary
/// (case-sensitive exact match). On a mismatch, fails before any mutating
/// call: an exact case-insensitive match yields a did-you-mean pointing at
/// the correctly cased id, otherwise the full valid-value list is shown.
///
/// No region vocabulary is hardcoded here — `valid` always comes from a
/// fresh `DatabaseClient::get_config()` call so the check tracks the API.
fn validate_region_values(flag: &str, provided: &[String], valid: &[&str]) -> Result<()> {
    for v in provided {
        if valid.contains(&v.as_str()) {
            continue;
        }
        if let Some(correct) = valid.iter().find(|id| id.eq_ignore_ascii_case(v)) {
            bail!(
                "{flag} value '{v}' is not valid — did you mean '{correct}'? \
                 Valid values: {}. Run `hoppy db config show` for the full list.",
                valid.join(", ")
            );
        }
        bail!(
            "{flag} value '{v}' is not a known region. Valid values: {}. \
             Run `hoppy db config show` for the full list.",
            valid.join(", ")
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Display rows
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, tabled::Tabled)]
struct DatabaseRow {
    #[tabled(rename = "ID")]
    id: String,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Storage")]
    storage_region: String,
    #[tabled(rename = "Primary")]
    primary_regions: String,
    #[tabled(rename = "Replicas")]
    replicas_regions: String,
    #[tabled(rename = "Size")]
    current_size: String,
    #[tabled(rename = "URL")]
    url: String,
}

impl From<&Database> for DatabaseRow {
    fn from(d: &Database) -> Self {
        Self {
            id: d.id.clone(),
            name: d.name.clone(),
            storage_region: d.storage_region.clone(),
            primary_regions: d.primary_regions.join(","),
            replicas_regions: d.replicas_regions.join(","),
            current_size: format_bytes(d.current_size_bytes),
            url: d.url.clone(),
        }
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
struct GroupRow {
    #[tabled(rename = "ID")]
    id: String,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Storage")]
    storage_region: String,
    #[tabled(rename = "Primary")]
    primary_regions: String,
    #[tabled(rename = "Replicas")]
    replicas_regions: String,
}

impl From<&DatabaseGroup> for GroupRow {
    fn from(g: &DatabaseGroup) -> Self {
        Self {
            id: g.id.clone(),
            name: g.name.clone(),
            storage_region: g.storage_region.clone(),
            primary_regions: g.primary_regions.join(","),
            replicas_regions: g.replicas_regions.join(","),
        }
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
struct TokenRedactedRow {
    #[tabled(rename = "Token")]
    token: String,
    #[tabled(rename = "Length")]
    length: usize,
    #[tabled(rename = "Authorization")]
    authorization: String,
    #[tabled(rename = "Expires At")]
    expires_at: String,
}

#[derive(serde::Serialize, tabled::Tabled)]
struct TokenRevealedRow {
    #[tabled(rename = "Token")]
    token: String,
    #[tabled(rename = "Authorization")]
    authorization: String,
    #[tabled(rename = "Expires At")]
    expires_at: String,
}

#[derive(serde::Serialize, tabled::Tabled)]
struct PingRow {
    #[tabled(rename = "OK")]
    ok: bool,
    #[tabled(rename = "Latency (ms)")]
    latency_ms: u64,
    #[tabled(rename = "Error")]
    error: String,
}

impl From<&PingResult> for PingRow {
    fn from(p: &PingResult) -> Self {
        Self {
            ok: p.ok,
            latency_ms: p.latency_ms,
            error: p.error.clone().unwrap_or_else(|| "-".to_owned()),
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    const GB: f64 = 1_073_741_824.0;
    const MB: f64 = 1_048_576.0;
    const KB: f64 = 1_024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.2} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
struct StorageRegionRow {
    #[tabled(rename = "ID")]
    id: String,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Group")]
    group: String,
}

impl From<&StorageRegion> for StorageRegionRow {
    fn from(r: &StorageRegion) -> Self {
        Self {
            id: r.id.clone(),
            name: r.name.clone(),
            group: r.group.clone(),
        }
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
struct RegionRow {
    #[tabled(rename = "ID")]
    id: String,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Group")]
    group: String,
    #[tabled(rename = "Lat")]
    latitude: f64,
    #[tabled(rename = "Lon")]
    longitude: f64,
}

impl From<&Region> for RegionRow {
    fn from(r: &Region) -> Self {
        Self {
            id: r.id.clone(),
            name: r.name.clone(),
            group: r.group.clone(),
            latitude: r.latitude,
            longitude: r.longitude,
        }
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
#[serde(rename_all = "PascalCase")]
struct LimitsRow {
    #[tabled(rename = "Current Databases")]
    current_databases: u32,
    #[tabled(rename = "Max Databases")]
    max_databases: u32,
}

impl From<&Limits> for LimitsRow {
    fn from(l: &Limits) -> Self {
        Self {
            current_databases: l.current_databases,
            max_databases: l.max_databases,
        }
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
struct GenerationRow {
    #[tabled(rename = "Generation")]
    generation: String,
    #[tabled(rename = "Created At")]
    created_at: String,
}

// ---------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------

fn confirm_destructive(prompt: &str, yes: bool) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    eprint!("{prompt} [y/N] ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let answer = line.trim().to_lowercase();
    if answer == "y" || answer == "yes" {
        Ok(true)
    } else {
        eprintln!("Aborted.");
        Ok(false)
    }
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub async fn handle(
    action: &DbAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    yes: bool,
    quiet: bool,
    record: Option<&str>,
    redact_cfg: &RedactConfig,
) -> Result<()> {
    let client = auth::database_client_with_reveal(&auth::ClientOpts {
        debug,
        dry_run,
        record,
        reveal_secrets: redact_cfg.reveal_all,
    })?;
    match action {
        DbAction::List {
            search,
            page,
            per_page,
            all,
        } => {
            let (databases, current_page, total_items, has_more_items) = if *all {
                let databases = client.list_all_databases(search.as_deref()).await?;
                let total = databases.len() as i64;
                (databases, 1, total, false)
            } else {
                let resp = client
                    .list_databases(page.unwrap_or(1), *per_page, search.as_deref())
                    .await?;
                (
                    resp.items,
                    resp.current_page,
                    resp.total_items,
                    resp.has_more_items,
                )
            };
            if let OutputFormat::Json = format {
                let envelope = PaginatedListJson {
                    items: &databases,
                    current_page,
                    total_items,
                    has_more_items,
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&envelope)
                        .context("failed to serialize to JSON")?
                );
            } else {
                let rows: Vec<DatabaseRow> = databases.iter().map(Into::into).collect();
                output::print_data(&rows, format);
                if has_more_items {
                    output::hints::tip(&format!(
                        "this is page {current_page} of {total_items} databases in total; \
                         --page or --all shows the rest"
                    ));
                }
            }
        }
        DbAction::Get { id } => {
            let db = client.get_database(id.get()).await?;
            print_database(&db, format, redact_cfg);
        }
        DbAction::Create {
            name,
            storage_region,
            primary_regions,
            replicas_regions,
            group,
        } => {
            validate_name(name)?;
            let id = if let Some(group) = group {
                client
                    .create_database_in_group(&CreateDatabasePayload::new(name, group))
                    .await?
                    .database
                    .id
            } else {
                let storage_region = storage_region
                    .as_deref()
                    .context("--storage-region is required")?;
                client
                    .create_database(&CreateDatabase::new(
                        name,
                        storage_region,
                        primary_regions.clone(),
                        replicas_regions.clone(),
                    ))
                    .await?
            };
            print_new_database(&client, &id, format, redact_cfg).await;
        }
        DbAction::Update {
            id,
            primary_regions,
            replicas_regions,
        } => {
            if primary_regions.is_empty() && replicas_regions.is_empty() {
                bail!(
                    "at least one update flag is required \
                     (--primary-region or --replicas-region)"
                );
            }
            let body = UpdateDatabase {
                primary_regions: (!primary_regions.is_empty()).then(|| primary_regions.clone()),
                replicas_regions: (!replicas_regions.is_empty()).then(|| replicas_regions.clone()),
            };
            let db = client.update_database(id.get(), &body).await?;
            print_database(&db, format, redact_cfg);
        }
        DbAction::Delete { id } => {
            let id = id.get();
            if !confirm_destructive(&format!("Delete database {id}?"), yes)? {
                return Ok(());
            }
            let deleted = client.delete_database(id).await?;
            output::print_mutation_result(
                format,
                "delete",
                "database",
                serde_json::json!({ "Id": deleted }),
                &format!("Deleted database {deleted}"),
            );
        }
        DbAction::Fork { id, target, date } => {
            validate_name(target)?;
            let resp = client
                .fork_database(
                    id.get(),
                    &ForkDatabasePayload {
                        slug: target.clone(),
                        date: date.clone(),
                    },
                )
                .await?;
            print_new_database(&client, &resp.database.id, format, redact_cfg).await;
        }
        DbAction::Restore { id, version } => {
            let id = id.get();
            if !confirm_destructive(
                &format!(
                    "Restore database {id} to generation {version}? Current data is overwritten."
                ),
                yes,
            )? {
                return Ok(());
            }
            let resp = client
                .restore_database(
                    id,
                    &RestoreVersionDatabasePayload {
                        generation: version.clone(),
                    },
                )
                .await?;
            output::print_mutation_result(
                format,
                "restore",
                "database",
                serde_json::json!({ "Generation": resp.generation }),
                &format!("Restored database to generation {}", resp.generation),
            );
        }
        DbAction::Versions {
            id,
            limit,
            older_than,
            newer_than,
        } => {
            let id = id.get();
            let body = ListVersionsDatabasePayload {
                limit: *limit,
                older_than: older_than.clone(),
                newer_than: newer_than.clone(),
            };
            let resp = client.list_database_versions(id, &body).await?;
            let rows: Vec<GenerationRow> = resp
                .generations
                .iter()
                .map(|g| GenerationRow {
                    generation: g.generation.clone(),
                    created_at: g.created_at.clone(),
                })
                .collect();
            output::print_data(&rows, format);
        }
        DbAction::Ping { id, token_file } => {
            let id = id.get();
            let db = client.get_database(id).await?;
            let token = if let Some(path) = token_file {
                tokio::fs::read_to_string(path)
                    .await
                    .with_context(|| format!("reading token file {path}"))?
                    .trim()
                    .to_owned()
            } else {
                let mint = client
                    .generate_database_token(id, &GenerateToken::new(Authorization::ReadOnly))
                    .await
                    .context("auto-minting read-only ping token")?;
                mint.token
            };
            let result = client.ping(&db.url, &token).await;
            // `db ping` is a predicate command: exit code carries the
            // success/failure signal. Under `--quiet` we skip the payload so
            // it can be used as `if hoppy db ping --id ... --quiet; then ...`.
            if !quiet {
                output::print_single(&PingRow::from(&result), format);
            }
            if !result.ok {
                bail!("ping failed: {}", result.error.unwrap_or_default());
            }
        }
        DbAction::Statistics { id, from, to } => {
            let id = id.get();
            let from = date::normalise_datetime(from)?;
            let to = date::normalise_datetime(to)?;
            let stats = client.get_database_statistics(id, &from, &to).await?;
            output::print_dynamic(&stats, format);
        }
        DbAction::Usage { id, from, to } => {
            let id = id.get();
            let from = date::normalise_datetime(from)?;
            let to = date::normalise_datetime(to)?;
            let usage = client.get_database_usage(id, &from, &to).await?;
            output::print_dynamic(&usage, format);
        }
        DbAction::ActiveUsage => {
            let resp = client.get_active_usage().await?;
            output::print_dynamic(&resp, format);
        }
        DbAction::Live { ids } => {
            if ids.is_empty() {
                bail!("at least one --id is required");
            }
            let resp = client.live_metrics(ids).await?;
            output::print_dynamic(&resp, format);
        }
        DbAction::Group { action } => {
            handle_group(&client, action, format, yes, redact_cfg).await?;
        }
        DbAction::Token { action } => handle_token(&client, action, format, redact_cfg).await?,
        DbAction::Config { action } => handle_config(&client, action, format).await?,
    }
    Ok(())
}

fn print_database(db: &Database, format: OutputFormat, redact_cfg: &RedactConfig) {
    output::print_single_vertical_with_cmd(db, format, redact_cfg, None);
}

/// Show a database that was just created. The API returns little more than its
/// ID, and a scoped key may be allowed to create but not to read: the database
/// exists either way, so a failed read is a warning, not an error.
async fn print_new_database(
    client: &DatabaseClient,
    id: &str,
    format: OutputFormat,
    redact_cfg: &RedactConfig,
) {
    match client.get_database(id).await {
        Ok(db) => print_database(&db, format, redact_cfg),
        Err(e) => {
            eprintln!("warning: created the database but could not read it back ({e:#})");
            output::print_mutation_result(
                format,
                "create",
                "database",
                serde_json::json!({ "Id": id }),
                &format!("Created database {id}"),
            );
        }
    }
}

async fn handle_group(
    client: &DatabaseClient,
    action: &DbGroupAction,
    format: OutputFormat,
    yes: bool,
    redact_cfg: &RedactConfig,
) -> Result<()> {
    match action {
        DbGroupAction::List { search } => {
            let resp = client.list_groups(search.as_deref()).await?;
            let rows: Vec<GroupRow> = resp.groups.iter().map(Into::into).collect();
            output::print_data(&rows, format);
        }
        DbGroupAction::Get { id } => {
            let id = id.get();
            let resp = client.get_group(id).await?;
            let row: GroupRow = (&resp.group).into();
            output::print_single(&row, format);
        }
        DbGroupAction::Create {
            display_name,
            storage_region,
            primary_regions,
            replicas_regions,
        } => {
            // Pre-flight against the live vocabulary before the mutating
            // call — a GET, so it still runs (and stays truthful) under
            // `--dry-run`. Wrong casing otherwise surfaces as a raw
            // JSON-schema dump or an upstream 500.
            let config = client.get_config().await?;
            let storage_ids: Vec<&str> = config
                .storage_region_available
                .iter()
                .map(|r| r.id.as_str())
                .collect();
            let primary_ids: Vec<&str> = config
                .primary_regions
                .iter()
                .map(|r| r.id.as_str())
                .collect();
            let replica_ids: Vec<&str> = config
                .replica_regions
                .iter()
                .map(|r| r.id.as_str())
                .collect();
            validate_region_values(
                "--storage-region",
                std::slice::from_ref(storage_region),
                &storage_ids,
            )?;
            validate_region_values("--primary-region", primary_regions, &primary_ids)?;
            validate_region_values("--replicas-region", replicas_regions, &replica_ids)?;

            let body = CreateDatabaseGroupPayload::new(
                display_name,
                storage_region,
                primary_regions.clone(),
                replicas_regions.clone(),
            );
            let resp = client.create_group(&body).await?;
            let row: GroupRow = (&resp.group).into();
            output::print_single(&row, format);
        }
        DbGroupAction::Update {
            id,
            display_name,
            primary_regions,
            replicas_regions,
        } => {
            let id = id.get();
            if display_name.is_none() && primary_regions.is_empty() && replicas_regions.is_empty() {
                bail!(
                    "at least one update flag is required \
                     (--display-name, --primary-region or --replicas-region)"
                );
            }
            let body = UpdateDatabaseGroupPayload {
                display_name: display_name.clone(),
                primary_regions: (!primary_regions.is_empty()).then(|| primary_regions.clone()),
                replicas_regions: (!replicas_regions.is_empty()).then(|| replicas_regions.clone()),
            };
            let resp = client.update_group(id, &body).await?;
            let row: GroupRow = (&resp.group).into();
            output::print_single(&row, format);
        }
        DbGroupAction::Delete { id } => {
            let id = id.get();
            if !confirm_destructive(
                &format!("Delete database group {id}? All databases in the group are affected."),
                yes,
            )? {
                return Ok(());
            }
            let resp = client.delete_group(id).await?;
            output::print_mutation_result(
                format,
                "delete",
                "database-group",
                serde_json::json!({ "Id": resp.group.id }),
                &format!("Deleted database group {}", resp.group.id),
            );
        }
        DbGroupAction::Stats { id, from, to } => {
            let id = id.get();
            let from = date::normalise_datetime(from)?;
            let to = date::normalise_datetime(to)?;
            let stats = client.get_group_stats(id, &from, &to).await?;
            output::print_dynamic_pascal(&stats, format);
        }
        DbGroupAction::Usage { id, from, to } => {
            let id = id.get();
            let from = date::normalise_datetime(from)?;
            let to = date::normalise_datetime(to)?;
            let usage = client.get_group_aggregated_usage(id, &from, &to).await?;
            output::print_dynamic_pascal(&usage, format);
        }
        DbGroupAction::Live { ids } => {
            if ids.is_empty() {
                bail!("at least one --id is required");
            }
            let resp = client.live_metrics_group(ids).await?;
            let value = live_groups_json(serde_json::to_value(&resp)?);
            output::print_dynamic(&value, format);
        }
        DbGroupAction::GenerateKeys {
            id,
            authorization,
            expires_at,
        } => {
            let id = id.get();
            let mut body = GenerateTokenDatabaseGroupPayload::new((*authorization).into());
            if let Some(ts) = expires_at {
                body.expires_at = Some(ts.clone());
            }
            let resp = client.generate_group_keys(id, &body).await?;
            print_minted_token(
                &resp.token,
                *authorization,
                resp.expires_at.as_deref(),
                format,
                redact_cfg,
            );
        }
        DbGroupAction::InvalidateKeys { id } => {
            let id = id.get();
            client.invalidate_group_keys(id).await?;
            output::print_mutation_result(
                format,
                "invalidate-keys",
                "database-group",
                serde_json::json!({ "Id": id }),
                &format!("Invalidated all keys for group {id}"),
            );
        }
    }
    Ok(())
}

/// The v1 answer with PascalCase keys, like `db live`. The group IDs are keys
/// too and must stay as they are.
fn live_groups_json(mut resp: serde_json::Value) -> serde_json::Value {
    let mut groups = resp["live_metrics"].take();
    if let Some(map) = groups.as_object_mut() {
        map.values_mut().for_each(output::pascalize_keys);
    }
    serde_json::json!({ "LiveMetrics": groups })
}

async fn handle_token(
    client: &DatabaseClient,
    action: &DbTokenAction,
    format: OutputFormat,
    redact_cfg: &RedactConfig,
) -> Result<()> {
    match action {
        DbTokenAction::Mint {
            db_id,
            authorization,
            expires_at,
        } => {
            let mut body = GenerateToken::new((*authorization).into());
            if let Some(ts) = expires_at {
                body.expires_at = Some(ts.clone());
            }
            let resp = client.generate_database_token(db_id, &body).await?;
            print_minted_token(
                &resp.token,
                *authorization,
                resp.expires_at.as_deref(),
                format,
                redact_cfg,
            );
        }
        DbTokenAction::Invalidate { db_id } => {
            client.revoke_database_tokens(db_id).await?;
            output::print_mutation_result(
                format,
                "invalidate-keys",
                "database-token",
                serde_json::json!({ "DbId": db_id }),
                &format!("Invalidated all keys for database {db_id}"),
            );
        }
    }
    Ok(())
}

fn print_minted_token(
    token: &str,
    authorization: TokenAuthorization,
    expires_at: Option<&str>,
    format: OutputFormat,
    redact_cfg: &RedactConfig,
) {
    let auth_str = match authorization {
        TokenAuthorization::FullAccess => "full-access",
        TokenAuthorization::ReadOnly => "read-only",
    };
    let expires = expires_at.unwrap_or("never").to_owned();
    if redact_cfg.reveal_field() {
        let row = TokenRevealedRow {
            token: token.to_owned(),
            authorization: auth_str.to_owned(),
            expires_at: expires,
        };
        output::print_single(&row, format);
    } else {
        let row = TokenRedactedRow {
            token: placeholder(token),
            length: token.chars().count(),
            authorization: auth_str.to_owned(),
            expires_at: expires,
        };
        output::print_single(&row, format);
    }
}

async fn handle_config(
    client: &DatabaseClient,
    action: &DbConfigAction,
    format: OutputFormat,
) -> Result<()> {
    match action {
        DbConfigAction::Show => {
            let resp = client.get_config().await?;
            render_config_show(&resp, format)?;
        }
        DbConfigAction::Limits => {
            let resp = client.get_config_limits().await?;
            match format {
                OutputFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&resp).context("failed to serialize to JSON")?
                ),
                OutputFormat::Table | OutputFormat::Text => {
                    let row: LimitsRow = (&resp).into();
                    output::print_single(&row, format);
                }
            }
        }
        DbConfigAction::Optimal { cdn_server_token } => {
            let resp = client.get_optimal(cdn_server_token).await?;
            println!("{}", serde_json::to_string_pretty(&resp)?);
        }
        DbConfigAction::OptimalSingle { cdn_server_token } => {
            let resp = client.get_optimal_single(cdn_server_token).await?;
            println!("{}", serde_json::to_string_pretty(&resp)?);
        }
    }
    Ok(())
}

fn render_config_show(resp: &Config, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(resp).context("failed to serialize to JSON")?
            );
        }
        OutputFormat::Table => {
            let storage: Vec<StorageRegionRow> = resp
                .storage_region_available
                .iter()
                .map(Into::into)
                .collect();
            let primary: Vec<RegionRow> = resp.primary_regions.iter().map(Into::into).collect();
            let replica: Vec<RegionRow> = resp.replica_regions.iter().map(Into::into).collect();
            eprintln!("Storage regions:");
            output::print_data(&storage, format);
            eprintln!("\nPrimary regions:");
            output::print_data(&primary, format);
            eprintln!("\nReplica regions:");
            output::print_data(&replica, format);
        }
        OutputFormat::Text => {
            for r in &resp.storage_region_available {
                println!("storage\t{}\t{}\t{}", r.id, r.name, r.group);
            }
            for r in &resp.primary_regions {
                println!(
                    "primary\t{}\t{}\t{}\t{}\t{}",
                    r.id, r.name, r.group, r.latitude, r.longitude
                );
            }
            for r in &resp.replica_regions {
                println!(
                    "replica\t{}\t{}\t{}\t{}\t{}",
                    r.id, r.name, r.group, r.latitude, r.longitude
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_follows_the_api_rules() {
        // Checked live 2026-12-23: 16 characters and a leading digit are fine.
        for ok in ["a", "my-app", "1hoppy-test", "abcdefghijklmnop"] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "abcdefghijklmnopq", "Foo", "my_app", "my app", "bücher"] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
        // 16 characters but 17 bytes: the problem is the letter, not the length.
        let err = validate_name("aaaaaaaaaaaaaaaü").unwrap_err().to_string();
        assert!(err.contains("lowercase"), "{err}");
    }

    #[test]
    fn live_groups_keep_their_ids() {
        let v = live_groups_json(serde_json::json!({
            "live_metrics": {
                "group_01HX": {"state": "Live", "metadata": {"main": "DE", "replicas": []}}
            }
        }));
        assert_eq!(
            v,
            serde_json::json!({
                "LiveMetrics": {
                    "group_01HX": {"State": "Live", "Metadata": {"Main": "DE", "Replicas": []}}
                }
            })
        );
    }
}
