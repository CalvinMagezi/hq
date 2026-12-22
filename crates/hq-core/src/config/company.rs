use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanyConfig {
    pub id: String,
    pub name: String,
    pub identity: CompanyIdentity,
    #[serde(default)]
    pub listeners: Vec<ListenerDef>,
    #[serde(default)]
    pub connectors: Vec<ConnectorBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListenerDef {
    pub id: String,
    pub kind: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorBinding {
    pub name: String,
    pub kind: String,
    /// For `gws`: the config directory of the Google account this company uses
    /// (`GOOGLE_WORKSPACE_CLI_CONFIG_DIR`). `~/` is the home folder. Unset is gws's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanyIdentity {
    pub contact_name: String,
    pub role: String,
}

impl CompanyConfig {
    /// The Google account folder of this company's `gws` connector, `~/` expanded. `None` for
    /// gws's default account.
    pub fn gws_config_dir(&self) -> Option<std::path::PathBuf> {
        self.connectors
            .iter()
            .find(|b| b.kind == "gws")
            .and_then(|b| b.config_dir.as_deref())
            .filter(|d| !d.trim().is_empty())
            .map(expand_home)
    }
}

/// `~/x` under this user's home; any other path as written.
pub fn expand_home(path: &str) -> std::path::PathBuf {
    match (path.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => std::path::PathBuf::from(path),
    }
}

/// Look up a company by id from a slice. Returns `None` if not found.
pub fn company_by_id<'a>(companies: &'a [CompanyConfig], id: &str) -> Option<&'a CompanyConfig> {
    companies.iter().find(|c| c.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_companies() -> Vec<CompanyConfig> {
        vec![
            CompanyConfig {
                id: "northwind".into(),
                name: "Northwind Logistics".into(),
                identity: CompanyIdentity {
                    contact_name: "Alice Example".into(),
                    role: "CTO".into(),
                },
                listeners: vec![],
                connectors: vec![],
            },
            CompanyConfig {
                id: "acme".into(),
                name: "AcmeCorp".into(),
                identity: CompanyIdentity {
                    contact_name: "Alice Example".into(),
                    role: "Director".into(),
                },
                listeners: vec![],
                connectors: vec![],
            },
        ]
    }

    #[test]
    fn deserializes_listeners_and_connectors() {
        let yaml = r#"
id: northwind
name: Northwind Logistics Limited
identity:
  contact_name: Alice Example
  role: CTO
listeners:
  - id: gmail-inbox
    kind: email
    path: /trigger/northwind/email-triage
    secret_ref: hq-northwind-listener
connectors:
  - name: gmail
    kind: gws
    secret_ref: null
  - name: zoho-mail
    kind: imap_smtp
    secret_ref: hq-northwind-zoho
flows:
  email-reply: inbox-lieutenant-send
  invoice-send: northwind-invoice
budget:
  monthly_usd: 50.0
  alert_at: 0.8
"#;
        let c: CompanyConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(c.listeners.len(), 1);
        assert_eq!(c.listeners[0].path, "/trigger/northwind/email-triage");
        assert_eq!(c.connectors.len(), 2);
        assert_eq!(c.connectors[1].kind, "imap_smtp");
    }

    #[test]
    fn company_by_id_found() {
        let companies = two_companies();
        let c = company_by_id(&companies, "acme").unwrap();
        assert_eq!(c.identity.role, "Director");
    }

    #[test]
    fn company_by_id_not_found() {
        let companies = two_companies();
        assert!(company_by_id(&companies, "unknown").is_none());
    }
}
