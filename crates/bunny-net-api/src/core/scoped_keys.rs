//! Types for bunny.net's scoped API keys (`/apikey/scoped`).
//!
//! A scoped key goes into the same `AccessKey` header as the account API key
//! but only reaches the permissions, resources and IP addresses it was created
//! with. Only the account key (or a scoped key with `GlobalAllow`) can manage
//! scoped keys.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::recording::redact::SCOPED_API_KEY_PREFIX;

/// Returns `true` when `key` is a scoped API key rather than the account key.
pub fn is_scoped_api_key(key: &str) -> bool {
    key.starts_with(SCOPED_API_KEY_PREFIX)
}

/// A scoped API key's metadata. The key itself is never returned here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScopedApiKey {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Addresses or CIDR blocks allowed to use the key; empty means any.
    #[serde(default)]
    pub valid_ips: Option<Vec<String>>,
    /// UTC expiry, or `None` when the key never expires.
    #[serde(default)]
    pub expiry: Option<String>,
    /// Granted permissions. The API returns them lowercased (`pullzone.read`).
    #[serde(default)]
    pub permissions: Option<Vec<String>>,
    /// Reachable resources by lowercased resource type.
    #[serde(default)]
    pub resources: Option<BTreeMap<String, Vec<ScopedApiKeyResource>>>,
    /// User who created the key: the account owner or a team member.
    #[serde(default)]
    pub owner_id: Option<String>,
    /// The key skips permission and resource checks.
    #[serde(default)]
    pub global_allow: bool,
}

/// One resource a scoped key can reach; an `id` of `*` means all of that type.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScopedApiKeyResource {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

/// Request body for `POST /apikey/scoped`.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CreateScopedApiKey {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub valid_ips: Vec<String>,
    /// Omitted means the key never expires.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expiry: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    /// Resource ids by lowercased resource type, or `["*"]` for all of them.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub resources: BTreeMap<String, Vec<String>>,
    pub global_allow: bool,
}

/// Request body for `POST /apikey/scoped/{id}/copy`.
///
/// Every field left `None` is taken from the source key. `resources` is merged
/// with the source key's entries per resource type.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CopyScopedApiKey {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_ips: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expiry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<BTreeMap<String, Vec<String>>>,
    /// Send `Some(false)` when restricting a copy: a key copied from one with
    /// `GlobalAllow` otherwise inherits full access.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_allow: Option<bool>,
}

/// Response of the create and copy calls: the only time `key` is returned.
///
/// `Debug` is not derived so the key cannot end up in a log line by accident.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CreatedScopedApiKey {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
}

/// A resource type and the permissions that can be granted for it, as
/// returned by `GET /apikey/scoped/permissions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScopedResourceType {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Permissions by name, e.g. `PullZone.Read`.
    #[serde(default)]
    pub permissions: Option<BTreeMap<String, ScopedPermission>>,
}

/// Details of one grantable permission.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScopedPermission {
    /// Only effective when the key covers all resources of the type.
    #[serde(default)]
    pub wildcard_only: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_key_is_told_apart_from_account_key() {
        assert!(is_scoped_api_key("bnyscpd_abc-DEF_123"));
        assert!(!is_scoped_api_key(
            "11111111-2222-4333-8444-55555555555566666666-7777-4888-9999-000000000000"
        ));
        assert!(!is_scoped_api_key(""));
    }

    #[test]
    fn create_body_omits_unset_fields() {
        let body = CreateScopedApiKey {
            name: "ci".to_owned(),
            permissions: vec!["PullZone.Purge".to_owned()],
            resources: BTreeMap::from([("pullzone".to_owned(), vec!["7".to_owned()])]),
            ..CreateScopedApiKey::default()
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({
                "Name": "ci",
                "Permissions": ["PullZone.Purge"],
                "Resources": {"pullzone": ["7"]},
                "GlobalAllow": false,
            })
        );
    }

    #[test]
    fn copy_body_distinguishes_unset_from_cleared() {
        let body = CopyScopedApiKey {
            name: "copy".to_owned(),
            valid_ips: Some(vec![]),
            ..CopyScopedApiKey::default()
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({"Name": "copy", "ValidIps": []})
        );
    }
}
