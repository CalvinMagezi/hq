//! The far end of a remote connection. HQ reaches a host on another machine
//! over ssh, and the key it presents is pinned to one command, `hq host gate`.
//! That command reads one request from stdin, checks the method against an
//! allowlist, forwards it to the host's local socket and prints the reply. The
//! key can therefore do nothing but call the host API. That API can start any
//! command (`agent.spawn`), so the key is as powerful as a shell as the user who
//! runs the host: pin it to one source address and treat it like an ssh login.

use crate::client::{Client, ClientError};
use serde_json::{Value, json};
use std::path::Path;

/// Largest request read from stdin.
pub const MAX_GATE_INPUT: usize = 1_000_000;
/// Exit status for a refused request, as the host gate uses.
pub const GATE_DENIED_EXIT: i32 = 64;

/// Methods a remote caller may use. `host.stop` is left out (a remote key must
/// not end the host), and so is `agent.report`, which belongs to the agent's own
/// hooks on the machine where it runs. `host.lockdown` is in so HQ can stop a
/// machine's agents from anywhere; unlocking has no method at all. The three `host.update_*`
/// methods let HQ ask the host to update itself: the host pulls and checks the signed release
/// on its own and nothing the caller sends becomes a file or a command (`crate::update`).
/// `host.exec` runs one command with the machine's own logins; HQ asks for it only after the owner
/// approved that exact command on a card (`host_run`), and the key is already as powerful as a
/// shell (`agent.spawn`). The four `phone.*` methods reach the owner's phone through adb, but only
/// as typed operations from a fixed list inside a fifteen minute session the owner approved
/// (`phone_adb`); there is no method that takes a command. The two `host.clean_*` methods give disk back
/// from a fixed list of places by id (`crate::clean`); there is no method that takes a path. The two
/// `host.ops_*` methods restart one of HQ's own services, stop a process HQ started, sleep or
/// restart the machine (`crate::ops`); none takes a command, a service name or a bare process
/// number. The `screen.*` methods are the computer's own screen (`hq_screen`): one still
/// picture, and pointer and key actions from a fixed list. A locked-down host refuses both. The four
/// `host.restore_*` methods keep a picture of a git repository around a command and put back what the
/// command changed, by point id (`crate::restore`); none takes a command or a ref name.
const ALLOWED: &[&str] = &[
    "host.status",
    "host.facts",
    "host.clean_look",
    "host.clean_apply",
    "host.ops_look",
    "host.ops_apply",
    "host.restore_begin",
    "host.restore_seal",
    "host.restore_undo",
    "host.restore_list",
    "host.update_check",
    "host.update_apply",
    "host.update_confirm",
    "host.programs",
    "host.realpath",
    "host.lockdown",
    "host.hold_awake",
    "host.quota",
    "host.usage",
    "host.workspace",
    "host.dirs",
    "host.mkdir",
    "worktree.add",
    "worktree.remove",
    "worktree.status",
    "worktree.integrate",
    "worktree.publish",
    "pr.checks",
    "pr.merge",
    "host.exec",
    // A shell of the owner's own that stays open (`crate::terminal`): what `host.exec` can do, kept.
    "host.terminal_open",
    // Files the owner's chat moves (`crate::owner_files`): within what `host.exec` can do.
    "host.file_look",
    "host.file_read",
    "host.file_write",
    // One login or key from a file of the owner's to the Lockbox (`crate::credential_intake`): less
    // than `host.file_read` gives, and out of the file after that: less than `host.file_write` does.
    "host.credential_look",
    "host.credential_take",
    "host.credential_clean",
    "host.credential_sweep",
    // The owner's own Google Cloud client to the Lockbox, from the one place `gws` keeps it.
    "host.google_client_look",
    "host.google_client_take",
    "host.tool_run",
    "host.tool_clear",
    "secret.deliver",
    "desktop.look",
    "desktop.term",
    // A new terminal of the owner's own in the desktop app (`crate::desk_term`): a shell, which this
    // key can already start.
    "desktop.term_open",
    "desktop.mod_list",
    "desktop.mod_put",
    "desktop.mod_set",
    "desktop.mod_undo",
    "desktop.mod_remove",
    "screen.status",
    "screen.look",
    "screen.ui",
    "screen.act",
    "screen.app_look",
    "screen.app_ui",
    "screen.app_act",
    "screen.clipboard",
    "screen.unlock",
    "screen.phone_look",
    "screen.phone_ui",
    "screen.phone_act",
    "screen.phone_unlock",
    "screen.phone_pair",
    "screen.phone_restore",
    "screen.phone_keep_out",
    "e2e.open",
    "e2e.call",
    "e2e.close",
    "e2e.list",
    // The owner's Chrome. Acting and the grant carry an approval the hub signed with its gate key
    // (`browser_approval`); the host checks it against the gate's authorized keys. Reads and tab
    // management need no approval, so a caller of this list reads the owner's tabs: the ssh gate
    // key is as powerful as a shell already, so that widens nothing.
    "browser.challenge",
    "browser.logins",
    "browser.describe",
    "browser.login_form",
    "browser.profiles",
    "browser.tabs",
    "browser.focus",
    "browser.open",
    "browser.close",
    "browser.look",
    "browser.changes",
    "browser.act",
    "browser.act_batch",
    "browser.screenshot",
    "browser.wait",
    "browser.lend",
    "browser.helper",
    "browser.console_errors",
    "browser.network_errors",
    "browser.grant",
    "browser.revoke",
    "browser.revoke_all",
    // Captions of meetings the owner took notes of. Read and forgotten like his tabs are read: the
    // same key that reads a tab could read the call's page.
    "browser.meet_list",
    "browser.meet_read",
    "browser.meet_done",
    "phone.status",
    "phone.start",
    "phone.stop",
    "phone.run",
    // HQ's own coder in a worktree here (`crate::coder_jobs`): it runs behind the wall, with no key,
    // which is less than `agent.spawn` gives.
    "coder.open",
    "coder.send",
    "coder.recv",
    "coder.close",
    "events.poll",
    "agent.spawn",
    "agent.list",
    "agent.get",
    "agent.egress",
    "agent.read",
    "agent.read_since",
    "agent.follow",
    "agent.pending",
    "agent.answer",
    "agent.head",
    "agent.files",
    "agent.image",
    "agent.send_text",
    "agent.paste",
    "agent.prompt",
    "agent.send_keys",
    "agent.resize",
    "agent.wait",
    "agent.keep",
    "agent.kill",
    "agent.remove",
    "agent.awaiting",
    "agent.resume",
    "agent.set_resume",
    "agent.hook_flags",
    "agent.mcp_config",
];

#[derive(Debug, PartialEq, Eq)]
pub struct Denied(pub String);

/// The method and params from the request HQ sends: a JSON array of two
/// strings, the method name and the params as JSON text, so no shell ever
/// parses either.
pub fn parse_request(input: &str) -> Result<(String, Value), Denied> {
    if input.len() > MAX_GATE_INPUT {
        return Err(Denied("request too large".into()));
    }
    let parts: Vec<String> = serde_json::from_str(input)
        .map_err(|_| Denied("expected a JSON array of method and params".into()))?;
    let [method, params] = <[String; 2]>::try_from(parts)
        .map_err(|_| Denied("expected exactly a method and its params".into()))?;
    if !ALLOWED.contains(&method.as_str()) {
        return Err(Denied(format!(
            "method {method:?} is not allowed through the gate"
        )));
    }
    let params: Value =
        serde_json::from_str(&params).map_err(|_| Denied("params must be JSON".into()))?;
    if !params.is_object() {
        return Err(Denied("params must be a JSON object".into()));
    }
    Ok((method, params))
}

/// Runs the request against the host in `dir` and returns the reply as one
/// JSON line: `{"result": ...}` or `{"error": {"code", "message"}}`. A host
/// that cannot be reached is an error reply too, with code `unreachable`.
pub fn forward(dir: &Path, method: &str, params: Value) -> String {
    let reply = Client::connect(dir).and_then(|mut c| c.call(method, params));
    let body = match reply {
        Ok(result) => json!({ "result": result }),
        Err(ClientError::Remote { code, message }) => {
            json!({ "error": { "code": code, "message": message } })
        }
        Err(other) => json!({ "error": { "code": "unreachable", "message": other.to_string() } }),
    };
    body.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, params: &str) -> String {
        serde_json::to_string(&[method, params]).unwrap()
    }

    #[test]
    fn a_remote_caller_can_use_a_stored_screen_password_but_never_set_or_drop_it() {
        assert!(parse_request(&request("screen.unlock", "{}")).is_ok());
        assert!(parse_request(&request("screen.unlock_set", r#"{"password":"x"}"#)).is_err());
        assert!(parse_request(&request("screen.unlock_forget", "{}")).is_err());
    }

    #[test]
    fn a_remote_caller_can_lock_a_host_but_never_unlock_it() {
        assert!(parse_request(&request("host.lockdown", r#"{"reason":"r"}"#)).is_ok());
        assert!(parse_request(&request("host.unlock", "{}")).is_err());
    }

    #[test]
    fn a_remote_caller_can_keep_and_use_restore_points_by_id_and_has_no_way_to_name_a_ref() {
        for m in ["begin", "seal", "undo", "list"] {
            let method = format!("host.restore_{m}");
            assert!(parse_request(&request(&method, "{}")).is_ok(), "{method}");
        }
        assert!(parse_request(&request("host.restore", "{}")).is_err());
        assert!(parse_request(&request("host.restore_apply", "{}")).is_err());
    }

    #[test]
    fn a_remote_caller_can_look_at_and_clean_a_disk_by_id_only() {
        assert!(parse_request(&request("host.clean_look", "{}")).is_ok());
        assert!(parse_request(&request("host.clean_apply", r#"{"ids":["cache:npm"]}"#)).is_ok());
        assert!(parse_request(&request("host.clean", r#"{"path":"/"}"#)).is_err());
    }

    #[test]
    fn a_remote_caller_can_read_machine_facts_which_take_no_arguments_and_no_card() {
        assert!(parse_request(&request("host.facts", "{}")).is_ok());
    }

    #[test]
    fn a_remote_caller_can_read_lane_quota() {
        assert!(parse_request(&request("host.quota", "{}")).is_ok());
    }

    #[test]
    fn a_remote_caller_can_resolve_paths_and_read_a_sessions_egress_log() {
        // The sandbox grants broker decides against the session computer's paths and its
        // sandbox_denials tool reads the egress log, both from an HQ that runs elsewhere.
        assert!(parse_request(&request("host.realpath", r#"{"paths":["/a"]}"#)).is_ok());
        assert!(parse_request(&request("agent.egress", r#"{"name":"a"}"#)).is_ok());
    }

    #[test]
    fn the_hubs_term_rides_in_the_params_through_the_gate() {
        let (m, p) =
            parse_request(&request("agent.spawn", r#"{"name":"a","_hq_term":3}"#)).unwrap();
        assert_eq!(m, "agent.spawn");
        assert_eq!(p["_hq_term"], 3);
    }

    #[test]
    fn an_allowed_method_with_object_params_is_accepted() {
        let (m, p) = parse_request(&request("agent.get", r#"{"name":"a"}"#)).unwrap();
        assert_eq!(m, "agent.get");
        assert_eq!(p["name"], "a");
    }

    #[test]
    fn a_paired_machines_dialogs_can_be_read_and_answered() {
        // A server HQ drives agents on a paired laptop through this gate, so everything the
        // session tools call must pass it: reading a dialog, answering it, following output.
        for method in [
            "agent.pending",
            "agent.answer",
            "agent.read_since",
            "agent.follow",
            "agent.resize",
            "agent.head",
            "agent.files",
            "agent.image",
            "worktree.add",
            "worktree.remove",
            "worktree.status",
            "worktree.integrate",
            "worktree.publish",
            "pr.checks",
            "pr.merge",
            "host.exec",
            "host.terminal_open",
            "host.file_look",
            "host.file_read",
            "host.file_write",
            "host.tool_run",
            "host.tool_clear",
            "secret.deliver",
            "desktop.look",
            "desktop.term",
            // A new terminal of the owner's own in the desktop app (`crate::desk_term`): a shell, which this
            // key can already start.
            "desktop.term_open",
            "desktop.mod_list",
            "desktop.mod_put",
            "desktop.mod_set",
            "desktop.mod_undo",
            "desktop.mod_remove",
            "screen.status",
            "screen.look",
            "screen.ui",
            "screen.act",
            "screen.app_look",
            "screen.app_ui",
            "screen.app_act",
            "screen.clipboard",
            "screen.unlock",
            "screen.phone_look",
            "screen.phone_ui",
            "screen.phone_act",
            "screen.phone_unlock",
            "screen.phone_pair",
            "screen.phone_restore",
            "screen.phone_keep_out",
            "e2e.open",
            "e2e.call",
            "e2e.close",
            "e2e.list",
            "phone.status",
            "phone.start",
            "phone.stop",
            "phone.run",
        ] {
            assert!(
                parse_request(&request(method, r#"{"name":"a"}"#)).is_ok(),
                "{method}"
            );
        }
    }

    #[test]
    fn methods_a_remote_key_must_not_reach_are_refused() {
        for method in [
            "host.stop",
            "agent.report",
            "hello",
            "agent.nope",
            "desktop.mod_exec",
            "desktop.write",
            "phone.shell",
            "phone.exec",
            "",
        ] {
            assert!(parse_request(&request(method, "{}")).is_err(), "{method}");
        }
    }

    #[test]
    fn malformed_requests_are_refused() {
        for bad in [
            "not json",
            "[]",
            r#"["agent.list"]"#,
            r#"["agent.list","{}","extra"]"#,
            r#"{"method":"agent.list"}"#,
            &request("agent.list", "[1]"),
            &request("agent.list", "not json"),
        ] {
            assert!(parse_request(bad).is_err(), "{bad}");
        }
        assert!(parse_request(&"x".repeat(MAX_GATE_INPUT + 1)).is_err());
    }

    #[test]
    fn a_host_that_is_not_running_gives_an_error_reply_not_a_crash() {
        let out = forward(Path::new("/nonexistent/run"), "agent.list", json!({}));
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["error"]["code"], "unreachable");
    }
}
