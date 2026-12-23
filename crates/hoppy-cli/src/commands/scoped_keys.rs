//! `hoppy apikey scoped`: manage scoped API keys.

use crate::auth;
use crate::cli::{OutputFormat, ResourceScope, ScopedKeyAction};
use crate::date;
use crate::output::{self, PaginatedListJson};
use crate::redact::RedactConfig;
use anyhow::{Context, Result, bail};
use bunny_net_api::core::{
    CopyScopedApiKey, CoreClient, CreateScopedApiKey, CreatedScopedApiKey, ScopedApiKey,
    ScopedResourceType,
};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

/// Resource ids by lowercased resource type; `*` means all of them.
type ResourceIds = BTreeMap<String, Vec<String>>;

// ---------------------------------------------------------------------------
// Display rows
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, tabled::Tabled)]
struct ScopedKeyRow {
    #[tabled(rename = "ID")]
    id: String,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Permissions")]
    permissions: String,
    #[tabled(rename = "Resources")]
    resources: String,
    #[tabled(rename = "Allowed IPs")]
    valid_ips: String,
    #[tabled(rename = "Expires")]
    expiry: String,
}

impl From<&ScopedApiKey> for ScopedKeyRow {
    fn from(k: &ScopedApiKey) -> Self {
        let list = |v: &Option<Vec<String>>, empty: &str| match v {
            Some(items) if !items.is_empty() => items.join(", "),
            _ => empty.to_owned(),
        };
        let (permissions, resources) = if k.global_allow {
            ("ALL".to_owned(), "ALL".to_owned())
        } else {
            (list(&k.permissions, "-"), summarise_resources(k))
        };
        Self {
            id: k.id.clone().unwrap_or_default(),
            name: k.name.clone().unwrap_or_default(),
            permissions,
            resources,
            valid_ips: list(&k.valid_ips, "any"),
            expiry: k.expiry.clone().unwrap_or_else(|| "never".to_owned()),
        }
    }
}

/// Vertical table/text view of one key: the list row plus its description.
#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ScopedKeyDetail {
    id: String,
    name: String,
    description: Option<String>,
    permissions: String,
    resources: String,
    allowed_ips: String,
    expires: String,
}

impl From<&ScopedApiKey> for ScopedKeyDetail {
    fn from(k: &ScopedApiKey) -> Self {
        let row = ScopedKeyRow::from(k);
        Self {
            id: row.id,
            name: row.name,
            description: k.description.clone(),
            permissions: row.permissions,
            resources: row.resources,
            allowed_ips: row.valid_ips,
            expires: row.expiry,
        }
    }
}

/// Render resources as `pullzone=12,34; storagezone=all`.
fn summarise_resources(key: &ScopedApiKey) -> String {
    let parts: Vec<String> = key
        .resources
        .iter()
        .flatten()
        .map(|(kind, items)| {
            let ids: Vec<&str> = items
                .iter()
                .filter_map(|r| r.id.as_deref())
                .map(|id| if id == "*" { "all" } else { id })
                .collect();
            let ids = if ids.is_empty() {
                "none".to_owned()
            } else {
                ids.join(",")
            };
            format!("{kind}={ids}")
        })
        .collect();
    if parts.is_empty() {
        "-".to_owned()
    } else {
        parts.join("; ")
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
struct PermissionRow {
    #[tabled(rename = "Permission")]
    permission: String,
    #[tabled(rename = "Resource Type")]
    resource_type: String,
    #[tabled(rename = "Product")]
    product: String,
    #[tabled(rename = "Needs All Resources")]
    wildcard_only: bool,
}

fn permission_rows(types: &BTreeMap<String, ScopedResourceType>) -> Vec<PermissionRow> {
    types
        .iter()
        .flat_map(|(kind, info)| {
            info.permissions
                .iter()
                .flatten()
                .map(move |(name, permission)| PermissionRow {
                    permission: name.clone(),
                    resource_type: kind.to_lowercase(),
                    product: info.display_name.clone().unwrap_or_default(),
                    wildcard_only: permission.wildcard_only,
                })
        })
        .collect()
}

#[derive(serde::Serialize, tabled::Tabled)]
struct CreatedKeyRow {
    #[serde(rename = "Id")]
    #[tabled(rename = "ID")]
    id: String,
    #[serde(rename = "Name")]
    #[tabled(rename = "Name")]
    name: String,
    #[serde(rename = "Key")]
    #[tabled(rename = "Key")]
    key: String,
}

// ---------------------------------------------------------------------------
// Handler
// ---------------------------------------------------------------------------

pub async fn handle(
    action: &ScopedKeyAction,
    format: OutputFormat,
    yes: bool,
    opts: &auth::ClientOpts<'_>,
) -> Result<()> {
    let client = auth::core_client(opts)?;
    match action {
        ScopedKeyAction::List { page, per_page } => {
            let list = client.list_scoped_api_keys(*page, *per_page).await?;
            if let OutputFormat::Json = format {
                print_json(&PaginatedListJson {
                    items: &list.items,
                    current_page: list.current_page,
                    total_items: list.total_items,
                    has_more_items: list.has_more_items,
                })?;
            } else {
                let rows: Vec<ScopedKeyRow> = list.items.iter().map(Into::into).collect();
                output::print_data(&rows, format);
            }
        }
        ScopedKeyAction::Get { id } => {
            let key = client.get_scoped_api_key(id.get()).await?;
            if let OutputFormat::Json = format {
                print_json(&key)?;
            } else {
                output::print_single_vertical_with_cmd(
                    &ScopedKeyDetail::from(&key),
                    format,
                    &RedactConfig::default(),
                    None,
                );
            }
        }
        ScopedKeyAction::Permissions => {
            let types = client.list_scoped_api_key_permissions().await?;
            if let OutputFormat::Json = format {
                print_json(&types)?;
            } else {
                output::print_data(&permission_rows(&types), format);
            }
        }
        ScopedKeyAction::Create {
            name,
            description,
            permissions,
            resources,
            global_allow,
            valid_ips,
            expiry,
            no_expiry: _,
        } => {
            let resources = resource_map(resources)?;
            check_grant(&client, permissions, &resources).await?;
            let body = CreateScopedApiKey {
                name: name.clone(),
                description: description.clone(),
                valid_ips: valid_ips.clone(),
                expiry: date::normalise_datetime_opt(expiry.as_deref())?,
                permissions: permissions.clone(),
                resources,
                global_allow: *global_allow,
            };
            let created = client.create_scoped_api_key(&body).await?;
            print_created(created, name, format)?;
        }
        ScopedKeyAction::Copy {
            id,
            name,
            description,
            permissions,
            resources,
            valid_ips,
            expiry,
        } => {
            let some_if_set = |v: &Vec<String>| (!v.is_empty()).then(|| v.clone());
            let id = id.get();
            let resources = resource_map(resources)?;
            let restricts = !permissions.is_empty() || !resources.is_empty();
            if restricts {
                let source = client.get_scoped_api_key(id).await?;
                let (permissions, resources) = copied_grant(&source, permissions, &resources)?;
                check_grant(&client, &permissions, &resources).await?;
            }
            let body = CopyScopedApiKey {
                name: name.clone(),
                description: description.clone(),
                valid_ips: some_if_set(valid_ips),
                expiry: date::normalise_datetime_opt(expiry.as_deref())?,
                permissions: some_if_set(permissions),
                resources: (!resources.is_empty()).then_some(resources),
                global_allow: restricts.then_some(false),
            };
            let created = client.copy_scoped_api_key(id, &body).await?;
            print_created(created, name, format)?;
        }
        ScopedKeyAction::Delete { id } => {
            let id = id.get();
            if !yes && !confirm_delete(id)? {
                return Ok(());
            }
            client.delete_scoped_api_key(id).await?;
            output::print_mutation_result(
                format,
                "delete",
                "scoped-api-key",
                serde_json::json!({ "Id": id }),
                &format!("Deleted scoped API key {id}"),
            );
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    let json = serde_json::to_string_pretty(value).context("failed to serialize to JSON")?;
    println!("{json}");
    Ok(())
}

/// Print a new key. It is never redacted: bunny returns it exactly once, so
/// hiding it would make the key unusable.
fn print_created(created: CreatedScopedApiKey, name: &str, format: OutputFormat) -> Result<()> {
    let id = created.id.unwrap_or_default();
    let Some(key) = created.key.filter(|k| !k.is_empty()) else {
        bail!("bunny.net created scoped API key '{id}' but did not return the key; delete it");
    };
    let row = CreatedKeyRow {
        id,
        name: name.to_owned(),
        key,
    };
    if let OutputFormat::Json = format {
        print_json(&row)?;
    } else {
        output::print_data(&[row], format);
    }
    output::hints::tip("store the key now, bunny.net never shows it again");
    Ok(())
}

/// Merge repeated `--resource` flags for the same type.
fn resource_map(scopes: &[ResourceScope]) -> Result<ResourceIds> {
    let mut map: ResourceIds = BTreeMap::new();
    for scope in scopes {
        map.entry(scope.kind.clone())
            .or_default()
            .extend(scope.ids.iter().cloned());
    }
    // `ResourceScope` checks this within one flag; merging can mix them again.
    for (kind, ids) in &map {
        if ids.len() > 1 && covers_all(ids) {
            bail!("--resource {kind}: `all` cannot be combined with specific ids");
        }
    }
    Ok(map)
}

fn covers_all(ids: &[String]) -> bool {
    ids.iter().any(|id| id == "*")
}

/// The permissions to check and the resources a restricted copy ends up with.
///
/// bunny keeps the source's entry for every resource type that is not
/// overridden. Inherited permissions are only checked where their resources
/// change, so a source key that is already inconsistent can still be copied.
fn copied_grant(
    source: &ScopedApiKey,
    permissions: &[String],
    overrides: &ResourceIds,
) -> Result<(Vec<String>, ResourceIds)> {
    if source.global_allow && permissions.is_empty() {
        bail!(
            "the source key has full access and no permissions to copy: pass --permission \
             together with --resource to restrict the copy"
        );
    }
    let mut resources: ResourceIds = source
        .resources
        .iter()
        .flatten()
        .map(|(kind, items)| {
            let ids = items.iter().filter_map(|r| r.id.clone()).collect();
            (kind.to_lowercase(), ids)
        })
        .collect();
    resources.extend(overrides.clone());
    // An empty entry denies the type.
    resources.retain(|_, ids| !ids.is_empty());

    let permissions = if permissions.is_empty() {
        source
            .permissions
            .iter()
            .flatten()
            .filter(|p| resource_type(p).is_some_and(|kind| overrides.contains_key(&kind)))
            .cloned()
            .collect()
    } else {
        permissions.to_vec()
    };
    Ok((permissions, resources))
}

/// The resource type a permission applies to: `PullZone.Read` -> `pullzone`.
fn resource_type(permission: &str) -> Option<String> {
    let (kind, _) = permission.split_once('.')?;
    Some(kind.to_lowercase())
}

/// Refuse permissions the key could never use.
async fn check_grant(
    client: &CoreClient,
    permissions: &[String],
    resources: &ResourceIds,
) -> Result<()> {
    check_permissions_have_resources(permissions, resources)?;
    let limited = |p: &String| {
        resource_type(p)
            .is_some_and(|kind| resources.get(&kind).is_some_and(|ids| !covers_all(ids)))
    };
    if permissions.iter().any(limited) {
        let types = client
            .list_scoped_api_key_permissions()
            .await
            .context("checking which permissions need access to all resources")?;
        check_wildcard_only(permissions, resources, &types)?;
    }
    Ok(())
}

/// Some permissions (e.g. `PullZone.Create`) only work on all resources of a
/// type; with specific ids they grant nothing.
fn check_wildcard_only(
    permissions: &[String],
    resources: &ResourceIds,
    types: &BTreeMap<String, ScopedResourceType>,
) -> Result<()> {
    for row in permission_rows(types).iter().filter(|r| r.wildcard_only) {
        let kind = &row.resource_type;
        let limited = resources.get(kind).is_some_and(|ids| !covers_all(ids));
        if limited
            && permissions
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&row.permission))
        {
            bail!(
                "permission '{}' only works on all resources: use `--resource {kind}=all` or \
                 leave the permission out",
                row.permission
            );
        }
    }
    Ok(())
}

/// bunny accepts a permission without a matching resource entry, but the key
/// can then never use it. Ask for the scope instead of silently granting all.
fn check_permissions_have_resources(permissions: &[String], resources: &ResourceIds) -> Result<()> {
    for permission in permissions {
        let Some(kind) = resource_type(permission) else {
            bail!(
                "invalid permission '{permission}': expected <Product>.<Action>, e.g. \
                 PullZone.Purge (see `hoppy apikey scoped permissions`)"
            );
        };
        if !resources.contains_key(&kind) {
            bail!(
                "permission '{permission}' needs a matching --resource: use \
                 `--resource {kind}=<id>` for specific ones or `--resource {kind}=all`"
            );
        }
    }
    Ok(())
}

fn confirm_delete(id: &str) -> Result<bool> {
    eprint!("Delete scoped API key {id}? Anything using it stops working. [y/N] ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let confirmed = matches!(line.trim().to_lowercase().as_str(), "y" | "yes");
    if !confirmed {
        eprintln!("Aborted.");
    }
    Ok(confirmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(s: &str) -> ResourceScope {
        s.parse().unwrap()
    }

    #[test]
    fn repeated_resources_are_merged_per_type() {
        let map = resource_map(&[
            scope("pullzone=1,2"),
            scope("PullZone=3"),
            scope("dnszone=all"),
        ])
        .unwrap();
        assert_eq!(map["pullzone"], ["1", "2", "3"]);
        assert_eq!(map["dnszone"], ["*"]);
    }

    #[test]
    fn permission_without_resource_is_refused() {
        let resources = resource_map(&[scope("pullzone=1")]).unwrap();
        let check = |p: &str| check_permissions_have_resources(&[p.to_owned()], &resources);
        assert!(check("PullZone.Purge").is_ok());
        let err = check("DnsZone.Read").unwrap_err().to_string();
        assert!(err.contains("--resource dnszone=all"), "{err}");
        assert!(check("Purge").is_err());
    }

    #[test]
    fn all_is_not_merged_with_specific_ids() {
        for flags in [
            ["pullzone=1", "pullzone=all"],
            ["pullzone=all", "PullZone=1"],
        ] {
            let err = resource_map(&flags.map(scope)).unwrap_err().to_string();
            assert!(err.contains("cannot be combined"), "{err}");
        }
    }

    #[test]
    fn copied_grant_merges_resources_like_bunny_does() {
        let source: ScopedApiKey = serde_json::from_value(serde_json::json!({
            "Permissions": ["pullzone.read", "dnszone.read"],
            "Resources": {
                "pullzone": [{"Id": "1"}], "dnszone": [{"Id": "*"}], "storagezone": []
            },
        }))
        .unwrap();
        let overrides = resource_map(&[scope("pullzone=2")]).unwrap();

        // Only the inherited permission whose resources change is checked.
        let (permissions, resources) = copied_grant(&source, &[], &overrides).unwrap();
        assert_eq!(permissions, ["pullzone.read"]);
        assert_eq!(resources["pullzone"], ["2"]);
        assert_eq!(resources["dnszone"], ["*"]);
        // An empty entry denies the type, so it backs no permission.
        assert!(!resources.contains_key("storagezone"));

        let requested = ["StorageZone.Read".to_owned()];
        let (permissions, resources) = copied_grant(&source, &requested, &overrides).unwrap();
        assert_eq!(permissions, requested);
        assert!(check_permissions_have_resources(&permissions, &resources).is_err());
    }

    #[test]
    fn full_access_key_needs_permissions_to_be_restricted() {
        let source: ScopedApiKey =
            serde_json::from_value(serde_json::json!({"GlobalAllow": true})).unwrap();
        let overrides = resource_map(&[scope("pullzone=2")]).unwrap();
        assert!(copied_grant(&source, &[], &overrides).is_err());
        assert!(copied_grant(&source, &["PullZone.Read".to_owned()], &overrides).is_ok());
    }

    #[test]
    fn row_summarises_scope_and_defaults() {
        let key: ScopedApiKey = serde_json::from_value(serde_json::json!({
            "Id": "abc", "Name": "ci", "Permissions": ["pullzone.read", "dnszone.read"],
            "Resources": {
                "pullzone": [{"Id": "12", "Name": "a"}, {"Id": "34", "Name": null}],
                "dnszone": [{"Id": "*", "Name": null}],
                "storagezone": []
            },
        }))
        .unwrap();
        let row = ScopedKeyRow::from(&key);
        assert_eq!(row.permissions, "pullzone.read, dnszone.read");
        assert_eq!(
            row.resources,
            "dnszone=all; pullzone=12,34; storagezone=none"
        );
        assert_eq!(row.valid_ips, "any");
        assert_eq!(row.expiry, "never");
    }

    #[test]
    fn row_shows_global_keys_as_unrestricted() {
        let key: ScopedApiKey =
            serde_json::from_value(serde_json::json!({"Id": "a", "GlobalAllow": true})).unwrap();
        let row = ScopedKeyRow::from(&key);
        assert_eq!(
            (row.permissions.as_str(), row.resources.as_str()),
            ("ALL", "ALL")
        );
    }
}
