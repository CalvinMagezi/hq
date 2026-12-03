//! Records a folder as trusted in the operator's `~/.claude.json`, which a sandboxed agent cannot
//! write, so Claude Code does not stop at its trust dialog.

use std::path::Path;

/// Records that the operator trusts `cwd` in `<home>/.claude.json`, which the
/// sandboxed agent cannot write, so Claude Code does not stop at its trust
/// dialog on every launch. Starting an agent there is the operator's choice.
pub(crate) fn record(home: &Path, cwd: &Path) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    const FILE_MODE: u32 = 0o600;
    let path = home.join(".claude.json");
    let mut doc: serde_json::Value = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(e) => return Err(e),
    };
    let key = cwd.to_string_lossy().into_owned();
    let projects = doc
        .as_object_mut()
        .ok_or_else(|| std::io::Error::other(".claude.json is not an object"))?
        .entry("projects")
        .or_insert_with(|| serde_json::json!({}));
    let entry = projects
        .as_object_mut()
        .ok_or_else(|| std::io::Error::other("projects is not an object"))?
        .entry(key)
        .or_insert_with(|| serde_json::json!({}));
    let Some(entry) = entry.as_object_mut() else {
        return Err(std::io::Error::other("a project entry is not an object"));
    };
    if entry.get("hasTrustDialogAccepted") == Some(&serde_json::Value::Bool(true)) {
        return Ok(());
    }
    entry.insert("hasTrustDialogAccepted".into(), true.into());
    let tmp = home.join(format!(".claude.json.hq-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(&tmp)?;
    file.write_all(serde_json::to_string_pretty(&doc)?.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_is_recorded_without_disturbing_the_rest() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(".claude.json");
        std::fs::write(
            &file,
            r#"{"mcpServers":{"a":{"command":"x"}},"projects":{"/p":{"allowedTools":["t"]}}}"#,
        )
        .unwrap();
        record(home.path(), Path::new("/p")).unwrap();
        record(home.path(), Path::new("/q")).unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(doc["mcpServers"]["a"]["command"], "x");
        assert_eq!(doc["projects"]["/p"]["allowedTools"][0], "t");
        assert_eq!(doc["projects"]["/p"]["hasTrustDialogAccepted"], true);
        assert_eq!(doc["projects"]["/q"]["hasTrustDialogAccepted"], true);
    }

    #[test]
    fn a_missing_file_is_created_private_and_a_broken_one_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        record(home.path(), Path::new("/p")).unwrap();
        let mode = std::fs::metadata(home.path().join(".claude.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let broken = tempfile::tempdir().unwrap();
        std::fs::write(broken.path().join(".claude.json"), "{not json").unwrap();
        assert!(record(broken.path(), Path::new("/p")).is_err());
        assert_eq!(
            std::fs::read_to_string(broken.path().join(".claude.json")).unwrap(),
            "{not json"
        );
    }
}
