use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};

/// Allow agents connected through the vault MCP server to create and
/// append Inbox notes. Off by default: the server is read-only.
pub const VAULT_MCP_WRITES_ENABLED: &str = "vault_mcp.writes.enabled";
/// Vault folder the MCP server serves. Empty means Notepad's default vault.
pub const VAULT_MCP_ROOT: &str = "vault_mcp.root";
/// Vault-relative folders or files that agents must never see.
pub const VAULT_MCP_EXCLUDE: &str = "vault_mcp.exclude";

pub struct VaultMcpSettingsProvider;

impl SettingsProvider for VaultMcpSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        vec![
            SettingSchema::new(
                VAULT_MCP_WRITES_ENABLED,
                SettingValue::Bool(false),
                SettingRule::Boolean,
            )
            .expect("vault mcp writes schema is valid"),
            SettingSchema::new(
                VAULT_MCP_ROOT,
                SettingValue::from(""),
                SettingRule::String {
                    max_length: Some(1024),
                },
            )
            .expect("vault mcp root schema is valid"),
            SettingSchema::new(
                VAULT_MCP_EXCLUDE,
                SettingValue::StringList(Vec::new()),
                SettingRule::StringList {
                    max_items: Some(200),
                    max_item_length: Some(512),
                },
            )
            .expect("vault mcp exclude schema is valid"),
        ]
    }
}
