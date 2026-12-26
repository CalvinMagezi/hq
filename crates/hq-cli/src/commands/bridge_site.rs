//! Serving a website from this phone behind its edge (`site_serve` on the `hq bridge run` loop),
//! for a phone, where the owner has no shell to edit `edge_apps` in.
//!
//! It writes one app, `site`, into `edge_apps`: a name of the owner's own, a port on this device,
//! and `step_aside`, so that other computers can serve the same name. Only this loop writes it,
//! and only the app that started the loop can reach it: `config_edit` still refuses `edge_apps`,
//! so no chat can publish a port. The bridge reads `edge_apps` when it starts, so the app
//! restarts it after a change. Operation: `docs/EDGE.md`.

use super::{Control, SHOWN_CHARS};
use anyhow::{Context, Result, anyhow, bail};
use hq_bridge::code::printable;
use hq_core::config::{EdgeAppsConfig, HqConfig, safe_write};
use hq_db::bridge as peers;
use serde_json::json;
use serde_yaml::{Mapping, Value};
use std::path::Path;

/// The one app this loop manages. Apps added to the file by hand are left as they are.
const APP: &str = "site";

/// The name and port `site` is served at, if it is.
#[derive(Debug, PartialEq, Eq)]
struct Site {
    domain: String,
    port: u16,
}

/// What the owner typed, as a bare name: a pasted address loses its scheme and its last slash.
fn bare_name(typed: &str) -> String {
    let lower = typed.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").unwrap_or(&lower);
    rest.strip_suffix('/').unwrap_or(rest).to_string()
}

fn mapping(value: Option<&Value>) -> Mapping {
    value
        .and_then(Value::as_mapping)
        .cloned()
        .unwrap_or_default()
}

fn parsed(text: &str) -> Result<Mapping> {
    match serde_yaml::from_str::<Value>(text).context("the config file does not parse as YAML")? {
        Value::Null => Ok(Mapping::new()),
        Value::Mapping(keys) => Ok(keys),
        _ => bail!("the config file's top level is not a mapping"),
    }
}

/// `content` without its top-level `edge_apps` block: that line and the indented and blank lines
/// under it.
fn without_block(content: &str) -> String {
    let mut inside = false;
    let mut out = String::with_capacity(content.len());
    for line in content.split_inclusive('\n') {
        if inside && (line.starts_with([' ', '\t']) || line.trim().is_empty()) {
            continue;
        }
        inside = line.starts_with("edge_apps:");
        if !inside {
            out.push_str(line);
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// `content` with `site` set to `change`, or taken out. Nothing outside `edge_apps` moves; comments
/// inside that block are not kept.
fn rewritten(content: &str, change: Option<(&str, &Site)>) -> Result<String> {
    let mut root = parsed(content)?;
    let mut block = mapping(root.get("edge_apps"));
    let mut apps = mapping(block.get("apps"));
    match change {
        Some((edge_domain, site)) => {
            let mut app = Mapping::new();
            app.insert("port".into(), site.port.into());
            app.insert(
                "domains".into(),
                Value::Sequence(vec![site.domain.clone().into()]),
            );
            app.insert("step_aside".into(), true.into());
            apps.insert(APP.into(), Value::Mapping(app));
            block.insert("domain".into(), edge_domain.into());
            block.insert("agree_to_ca_terms".into(), true.into());
        }
        None => {
            apps.remove(APP);
        }
    }

    let mut text = without_block(content);
    if apps.is_empty() {
        root.remove("edge_apps");
    } else {
        block.insert("apps".into(), Value::Mapping(apps));
        root.insert("edge_apps".into(), Value::Mapping(block.clone()));
        let mut only = Mapping::new();
        only.insert("edge_apps".into(), Value::Mapping(block));
        text.push_str(&serde_yaml::to_string(&only)?);
    }
    if parsed(&text)? != root {
        bail!("the edit would change more than edge_apps, so nothing was written");
    }
    Ok(text)
}

/// `edge_apps` as `text` has it.
fn edge_apps_in(text: &str) -> Result<EdgeAppsConfig> {
    match parsed(text)?.get("edge_apps") {
        Some(block) => Ok(serde_yaml::from_value(block.clone())?),
        None => Ok(EdgeAppsConfig::default()),
    }
}

fn site_in(config: &EdgeAppsConfig) -> Option<Site> {
    let app = config.apps.get(APP)?;
    Some(Site {
        domain: app.domains.first()?.clone(),
        port: app.port,
    })
}

/// Writes `site` into the config at `path`, once the whole of `edge_apps` would be served.
fn write_site(path: &Path, edge_domain: &str, site: &Site) -> Result<()> {
    let (content, _held) = safe_write::open_for_edit(path)?;
    let text = rewritten(&content, Some((edge_domain, site)))?;
    let mut config = if path.exists() {
        HqConfig::load_from_path(path)?
    } else {
        HqConfig::default()
    };
    config.edge_apps = edge_apps_in(&text)?;
    config.edge_apps_settings().map_err(|why| anyhow!(why))?;
    safe_write::write_config_text(path, &text)
}

fn remove_site(path: &Path) -> Result<()> {
    let (content, _held) = safe_write::open_for_edit(path)?;
    safe_write::write_config_text(path, &rewritten(&content, None)?)
}

fn read_site(path: &Path) -> Result<Option<Site>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(site_in(&edge_apps_in(&text)?))
}

fn serve_at(db: &hq_db::Database, domain: &str, port: u16) -> Result<()> {
    let edge = peers::edge_get(db)?.ok_or_else(|| anyhow!("register with an edge first"))?;
    let site = Site {
        domain: bare_name(domain),
        port,
    };
    write_site(&HqConfig::config_file_path(), &edge.domain, &site)
}

impl Control {
    /// Serves `domain` from `port` on this device. `agree_to_ca_terms` must be true: the name's
    /// certificate is asked for under the authority's subscriber agreement.
    pub(super) async fn site_serve(&self, domain: &str, port: u16, agree_to_ca_terms: bool) {
        if !agree_to_ca_terms {
            return self
                .fail(
                    "site_serve",
                    "the certificate authority's terms were not accepted",
                )
                .await;
        }
        match serve_at(self.bridge.db(), domain, port) {
            Ok(()) => self.site_event(true).await,
            Err(e) => self.fail("site_serve", format!("{e:#}")).await,
        }
    }

    pub(super) async fn site_stop(&self) {
        match remove_site(&HqConfig::config_file_path()) {
            Ok(()) => self.site_event(true).await,
            Err(e) => self.fail("site_stop", format!("{e:#}")).await,
        }
    }

    /// Says what is served. `restart` asks the app to start the bridge again, which reads the file.
    pub(super) async fn site_event(&self, restart: bool) {
        match read_site(&HqConfig::config_file_path()) {
            Ok(site) => {
                let on = site.is_some();
                let (domain, port) = site.map_or_else(Default::default, |s| (s.domain, s.port));
                self.emit(json!({
                    "event": "site", "on": on, "domain": printable(&domain, SHOWN_CHARS),
                    "port": port, "restart": restart,
                }))
                .await
            }
            Err(e) => self.fail("site_status", format!("{e:#}")).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXISTING: &str =
        "# mine\nws_port: 5678\nprofile: mobile\nmcp_connector:\n  enabled: false\n";

    fn temp_config(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    fn site(domain: &str, port: u16) -> Site {
        Site {
            domain: domain.into(),
            port,
        }
    }

    #[test]
    fn a_site_is_written_so_that_it_is_served_and_steps_aside() {
        let (_dir, path) = temp_config(EXISTING);
        write_site(&path, "edge.example.com", &site("www.example.org", 8080)).unwrap();

        let settings = HqConfig::load_from_path(&path)
            .unwrap()
            .edge_apps_settings()
            .unwrap()
            .unwrap();
        assert_eq!(settings.domain, "edge.example.com");
        assert_eq!(settings.apps[0].domains, ["www.example.org"]);
        assert_eq!(settings.apps[0].port, 8080);
        assert!(settings.apps[0].step_aside);
        assert_eq!(
            read_site(&path).unwrap(),
            Some(site("www.example.org", 8080))
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(EXISTING), "the rest is as it was: {text}");
    }

    #[test]
    fn changing_and_stopping_touch_only_the_site() {
        let by_hand = format!(
            "{EXISTING}edge_apps:\n  domain: edge.example.com\n  agree_to_ca_terms: true\n  apps:\n    notes:\n      port: 8088\n\n# after\nbackup:\n  enabled: false\n"
        );
        let (_dir, path) = temp_config(&by_hand);
        write_site(&path, "edge.example.com", &site("example.org", 8080)).unwrap();
        write_site(&path, "edge.example.com", &site("example.net", 8081)).unwrap();
        assert_eq!(read_site(&path).unwrap(), Some(site("example.net", 8081)));

        remove_site(&path).unwrap();
        assert_eq!(read_site(&path).unwrap(), None);
        let config = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(config.edge_apps.apps.keys().collect::<Vec<_>>(), ["notes"]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# after\nbackup:\n"), "{text}");
    }

    #[test]
    fn stopping_the_only_site_takes_the_block_out() {
        let (_dir, path) = temp_config(EXISTING);
        write_site(&path, "edge.example.com", &site("example.org", 8080)).unwrap();
        remove_site(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), EXISTING);
    }

    #[test]
    fn what_could_not_be_served_is_not_written() {
        let (_dir, path) = temp_config(EXISTING);
        for (domain, port) in [
            ("localhost", 8080),
            ("192.0.2.7", 8080),
            ("x.edge.example.com", 8080),
            ("example.org", 0),
            ("example.org", 5678),
        ] {
            assert!(
                write_site(&path, "edge.example.com", &site(domain, port)).is_err(),
                "{domain}:{port}"
            );
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), EXISTING);
    }

    #[test]
    fn a_pasted_address_is_read_as_its_name() {
        assert_eq!(bare_name(" https://WWW.Example.org/ "), "www.example.org");
        assert_eq!(bare_name("example.org"), "example.org");
        assert_eq!(bare_name("example.org/page"), "example.org/page");
    }
}
