//! `desktop.mod_*`: how HQ changes the desktop app on this computer. A desktop mod is one small
//! JSON file in `~/.hq/desktop/mods/` (format and checks: `hq-mods`, `docs/DESKTOP_MODS.md`); these
//! methods only put, switch, undo and remove such files, so nothing here runs a program or reads
//! anything. What a mod can then do is typing a listed command into one of the owner's terminals
//! when the owner presses its button or key, which the chat card showed in full before it was sent.
//!
//! The mod is checked by the same code that checks one dropped in by hand, so a mod that is not
//! whole is refused with its problems and nothing is written. `on: true` records the owner's yes
//! for exactly the bytes sent (the card they tapped); without it the app asks in its window.

use hq_mods::folder::Mods;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

type Failure = (&'static str, String);

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn params<T: for<'a> Deserialize<'a>>(p: &Value) -> Result<T, Failure> {
    serde_json::from_value(p.clone()).map_err(|e| ("bad_params", e.to_string()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PutParams {
    text: String,
    #[serde(default)]
    on: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetParams {
    id: String,
    on: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UndoParams {
    id: String,
    digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdParams {
    id: String,
}

/// Answers one `desktop.mod_*` method, or `None` when it is not one of these.
pub(crate) fn call(method: &str, p: &Value) -> Option<Result<Value, Failure>> {
    run(method, p, &crate::desk::desktop_dir())
}

fn run(method: &str, p: &Value, desktop_dir: &Path) -> Option<Result<Value, Failure>> {
    let mods = Mods::new(desktop_dir);
    Some(match method {
        "desktop.mod_list" => Ok(list(&mods)),
        "desktop.mod_put" => params::<PutParams>(p).and_then(|a| {
            mods.put(a.text.as_bytes(), a.on, now())
                .map(|put| {
                    json!({
                        "id": put.row.id,
                        "digest": put.digest,
                        "replaced": put.replaced,
                        "standing": put.row.standing,
                        "summary": put.row.summary,
                    })
                })
                .map_err(|problems| ("bad_mod", problems.join("; ")))
        }),
        "desktop.mod_set" => params::<SetParams>(p).and_then(|a| {
            mods.set(&a.id, a.on, now())
                .map(|_| list(&mods))
                .map_err(|e| ("bad_mod", e))
        }),
        "desktop.mod_undo" => params::<UndoParams>(p).and_then(|a| {
            mods.undo(&a.id, &a.digest, now())
                .map(|()| json!({ "undone": a.id }))
                .map_err(|e| ("cannot_undo", e))
        }),
        "desktop.mod_remove" => params::<IdParams>(p).and_then(|a| {
            mods.remove(&a.id)
                .map(|()| json!({ "removed": a.id }))
                .map_err(|e| ("bad_mod", e))
        }),
        _ => return None,
    })
}

/// Every file in the folder as the window sees it: name, standing, what it does, its problems.
fn list(mods: &Mods) -> Value {
    let v = mods.view();
    json!({ "mods": v.rows, "too_many": v.too_many })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOD: &str = r##"{"schema":1,"id":"evening","name":"Evening",
      "theme":{"background":"#1b1612","foreground":"#eadfcf","accent":"#d79a55"},
      "actions":[{"id":"t","label":"Tests","folder":"~/code/hq","run":"cargo test"}]}"##;

    fn ask(dir: &Path, method: &str, p: Value) -> Result<Value, Failure> {
        run(method, &p, dir).expect("a mod method")
    }

    #[test]
    fn put_then_list_then_undo_then_remove() {
        let dir = tempfile::tempdir().unwrap();
        let put = ask(
            dir.path(),
            "desktop.mod_put",
            json!({"text": MOD, "on": true}),
        )
        .unwrap();
        assert_eq!(put["id"], "evening");
        assert_eq!(put["standing"], "on");
        assert!(put["summary"].as_array().unwrap().len() >= 3);
        let listed = ask(dir.path(), "desktop.mod_list", json!({})).unwrap();
        assert_eq!(listed["mods"][0]["standing"], "on");
        ask(
            dir.path(),
            "desktop.mod_set",
            json!({"id": "evening", "on": false}),
        )
        .unwrap();
        let after = ask(dir.path(), "desktop.mod_list", json!({})).unwrap();
        assert_eq!(after["mods"][0]["standing"], "off");
        let undo = ask(
            dir.path(),
            "desktop.mod_undo",
            json!({"id": "evening", "digest": put["digest"]}),
        )
        .unwrap();
        assert_eq!(undo["undone"], "evening");
        assert_eq!(
            ask(dir.path(), "desktop.mod_list", json!({})).unwrap()["mods"],
            json!([])
        );
        ask(dir.path(), "desktop.mod_put", json!({"text": MOD})).unwrap();
        ask(dir.path(), "desktop.mod_remove", json!({"id": "evening"})).unwrap();
        assert_eq!(
            ask(dir.path(), "desktop.mod_list", json!({})).unwrap()["mods"],
            json!([])
        );
    }

    #[test]
    fn a_bad_mod_is_refused_with_its_problems_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let e = ask(
            dir.path(),
            "desktop.mod_put",
            json!({"text": MOD.replace("cargo test", "ls\\nrm -rf ~"), "on": true}),
        )
        .unwrap_err();
        assert_eq!(e.0, "bad_mod");
        assert!(e.1.contains("control or invisible"), "{}", e.1);
        assert!(
            !dir.path().join("mods").exists()
                || std::fs::read_dir(dir.path().join("mods")).unwrap().count() == 0
        );
    }

    #[test]
    fn unknown_fields_and_other_methods_are_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let e = ask(
            dir.path(),
            "desktop.mod_put",
            json!({"text": MOD, "path": "/etc"}),
        )
        .unwrap_err();
        assert_eq!(e.0, "bad_params");
        assert!(run("desktop.look", &json!({}), dir.path()).is_none());
        assert!(run("desktop.mod_exec", &json!({}), dir.path()).is_none());
    }
}
