//! `hoppy apikey scoped`: manage scoped API keys.

use crate::auth;
use crate::cli::{OutputFormat, ResourceScope, ScopedKeyAction};
use crate::date;
use crate::output::{self, PaginatedListJson};
use crate::redact::RedactConfig;
use anyhow::{Context, Result, bail};
use bunny_net_api::core::{
    CopyScopedApiKey, CreateScopedApiKey, CreatedScopedApiKey, ScopedApiKey, ScopedResourceType,
};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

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
            let resources = resource_map(resources);
            check_permissions_have_resources(permissions, &resources)?;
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
            let body = CopyScopedApiKey {
                name: name.clone(),
                description: description.clone(),
                valid_ips: some_if_set(valid_ips),
                expiry: date::normalise_datetime_opt(expiry.as_deref())?,
                permissions: some_if_set(permissions),
                resources: (!resources.is_empty()).then(|| resource_map(resources)),
            };
            let created = client.copy_scoped_api_key(id.get(), &body).await?;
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
fn resource_map(scopes: &[ResourceScope]) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for scope in scopes {
        map.entry(scope.kind.clone())
            .or_default()
            .extend(scope.ids.iter().cloned());
    }
    map
}

/// bunny accepts a permission without a matching resource entry, but the key
/// can then never use it. Ask for the scope instead of silently granting all.
fn check_permissions_have_resources(
    permissions: &[String],
    resources: &BTreeMap<String, Vec<String>>,
) -> Result<()> {
    for permission in permissions {
        let Some((kind, _)) = permission.split_once('.') else {
            bail!(
                "invalid permission '{permission}': expected <Product>.<Action>, e.g. \
                 PullZone.Purge (see `hoppy apikey scoped permissions`)"
            );
        };
        let kind = kind.to_lowercase();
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
        ]);
        assert_eq!(map["pullzone"], ["1", "2", "3"]);
        assert_eq!(map["dnszone"], ["*"]);
    }

    #[test]
    fn permission_without_resource_is_refused() {
        let resources = resource_map(&[scope("pullzone=1")]);
        let check = |p: &str| check_permissions_have_resources(&[p.to_owned()], &resources);
        assert!(check("PullZone.Purge").is_ok());
        let err = check("DnsZone.Read").unwrap_err().to_string();
        assert!(err.contains("--resource dnszone=all"), "{err}");
        assert!(check("Purge").is_err());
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
