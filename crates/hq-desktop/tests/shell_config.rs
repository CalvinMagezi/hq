//! Guards on the Tauri shell's configuration, read from the files themselves. The shell is not
//! built in this workspace (it needs a web view), so these tests are what keeps its security
//! settings from drifting: the CSP, which window may call which command, no plugins, no remote
//! content.

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn shell() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&read(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn conf() -> Value {
    json(&shell().join("src-tauri/tauri.conf.json"))
}

/// Every key anywhere in a JSON document.
fn keys(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                out.push(k.clone());
                keys(v, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
        _ => {}
    }
}

fn quoted(text: &str) -> BTreeSet<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_csp_is_strict_and_names_no_remote_origin() {
    let conf = conf();
    let csp = conf["app"]["security"]["csp"]
        .as_str()
        .expect("a CSP string");
    let directive = |name: &str| -> Vec<&str> {
        csp.split(';')
            .map(str::trim)
            .find_map(|d| d.strip_prefix(name))
            .unwrap_or_else(|| panic!("the CSP has no {name}"))
            .split_whitespace()
            .collect()
    };
    assert_eq!(directive("default-src"), ["'self'"]);
    assert_eq!(directive("script-src"), ["'self'"]);
    assert_eq!(directive("style-src"), ["'self'"]);
    assert_eq!(directive("object-src"), ["'none'"]);
    assert_eq!(directive("base-uri"), ["'none'"]);
    assert_eq!(directive("form-action"), ["'none'"]);
    assert_eq!(directive("frame-ancestors"), ["'none'"]);
    // The only connection the page may open is Tauri's own command channel.
    assert_eq!(directive("connect-src"), ["ipc:", "http://ipc.localhost"]);
    for forbidden in [
        "unsafe-inline",
        "unsafe-eval",
        "https:",
        "wss:",
        "ws:",
        "*",
        "data:",
        "blob:",
    ] {
        assert!(
            !csp.contains(forbidden),
            "the CSP allows {forbidden}: {csp}"
        );
    }
}

#[test]
fn the_web_view_is_locked_down() {
    let conf = conf();
    assert_eq!(conf["app"]["withGlobalTauri"], false);
    assert_eq!(conf["app"]["security"]["freezePrototype"], true);
    assert_eq!(conf["app"]["macOSPrivateApi"], false);
    // Every window is made in code, each with its navigation guard; none is declared here.
    assert_eq!(conf["app"]["windows"], serde_json::json!([]));
    assert_eq!(
        conf["app"]["security"]["capabilities"],
        serde_json::json!(["control", "terminals", "talk"])
    );
    assert!(
        conf.get("plugins").is_none(),
        "no plugin, so no updater, shell or autostart"
    );
    let mut all = Vec::new();
    keys(&conf, &mut all);
    for key in all {
        let k = key.to_lowercase();
        assert!(
            !k.contains("remote")
                && !k.contains("devurl")
                && !k.contains("dangerous")
                && !k.contains("updater"),
            "unexpected key {key}"
        );
    }
}

/// The permissions of one capability file, after checking it is for that web view alone.
fn capability(name: &str) -> BTreeSet<String> {
    let cap = json(&shell().join(format!("src-tauri/capabilities/{name}.json")));
    assert_eq!(cap["identifier"], name);
    // The pages share one window, so a capability is for one web view, never for the window.
    assert_eq!(cap["webviews"], serde_json::json!([name]));
    assert!(cap.get("remote").is_none() && cap.get("windows").is_none());
    let granted: BTreeSet<String> = cap["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_owned())
        .collect();
    let others: BTreeSet<&str> = granted
        .iter()
        .filter(|p| !p.starts_with("allow-"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        others,
        BTreeSet::from(["core:event:allow-listen", "core:event:allow-unlisten"]),
        "{name} may do more than call its commands and listen"
    );
    granted
        .iter()
        .filter_map(|p| p.strip_prefix("allow-"))
        .map(|c| c.replace('-', "_"))
        .collect()
}

#[test]
fn each_window_has_its_own_capability_and_together_they_grant_exactly_the_app_commands() {
    let dir = shell().join("src-tauri/capabilities");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert_eq!(files, ["control.json", "talk.json", "terminals.json"]);

    let control = capability("control");
    let terminals = capability("terminals");
    // One read-only command is shared: `hub_read` only asks this machine's own HQ for rows from a
    // closed list (`hq_desktop::hub_read`), and the Building window shows each paired computer's
    // state from it. Any other command granted to both windows is still a mistake.
    let shared: BTreeSet<String> = control.intersection(&terminals).cloned().collect();
    assert_eq!(shared, BTreeSet::from(["hub_read".to_string()]));
    for command in [
        "helpers_list",
        "helpers_check",
        "helper_try",
        "helper_try_stop",
        "helper_connect",
        "helper_disconnect",
        "helper_restore",
        "helper_signin",
    ] {
        assert!(control.contains(command), "{command} is not granted");
    }
    for folded in ["claude_status", "claude_change"] {
        assert!(!control.contains(folded), "{folded} was folded away");
    }
    // The Terminals window can run shells, so it gets no command that is not about them, except
    // the Update control in its sidebar (which takes no input but a second tap).
    assert_eq!(
        terminals,
        BTreeSet::from(
            [
                "terminals_start",
                "terminals_view",
                "terminals_act",
                "terminal_open",
                "terminal_input",
                "terminal_resize",
                "terminal_detach",
                "terminals_complete",
                "terminals_choose_folder",
                "terminals_reveal",
                "terminals_open_url",
                "desk_changes",
                "agent_usage",
                "workspace_show",
                "workspace_sidebar",
                "workspace_current",
                "hub_read",
                "hub_ask",
                "mods_view",
                "mods_set",
                "update_status",
                "update_check",
                "update_seen",
                "update_apply",
                "update_cancel_idle",
                "update_versions",
                "update_restart_host",
            ]
            .map(String::from)
        )
    );

    // The build manifest and the handler list say the same thing as the capabilities together.
    let talk = capability("talk");
    assert!(talk.is_disjoint(&control) && talk.is_disjoint(&terminals));
    let all: BTreeSet<String> = [&control, &terminals, &talk]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    let build = read(&shell().join("src-tauri/build.rs"));
    let manifest = build
        .split("const COMMANDS")
        .nth(1)
        .and_then(|rest| rest.split("];").next())
        .expect("a COMMANDS list in build.rs");
    assert_eq!(
        quoted(manifest),
        all,
        "build.rs and the capabilities disagree"
    );
    let commands = read(&shell().join("src-tauri/src/commands.rs"));
    let handler = commands
        .split("generate_handler![")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("a generate_handler! list");
    let in_handler: BTreeSet<String> = handler
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit("::").next().unwrap().to_owned())
        .collect();
    assert_eq!(in_handler, all, "the handler and the capabilities disagree");
    // Each command lives where its window's list says it does: the Terminals window's in
    // terminal_commands.rs, its desktop mods in mod_commands.rs and the Update control in
    // update_commands.rs.
    let terminal_source = read(&shell().join("src-tauri/src/terminal_commands.rs"))
        + &read(&shell().join("src-tauri/src/mod_commands.rs"))
        + &read(&shell().join("src-tauri/src/update_commands.rs"));
    for command in &terminals {
        assert!(
            terminal_source.contains(&format!("pub async fn {command}(")),
            "{command} is not in terminal_commands.rs, mod_commands.rs or update_commands.rs"
        );
    }
    let talk_source = read(&shell().join("src-tauri/src/talk_window.rs"));
    for command in &talk {
        assert!(
            talk_source.contains(&format!("pub async fn {command}(")),
            "{command} is not in talk_window.rs"
        );
    }
}

#[test]
fn the_shell_has_no_plugin_and_so_no_login_item_shell_access_or_updater() {
    let manifest = read(&shell().join("src-tauri/Cargo.toml"));
    for dep in manifest
        .lines()
        .filter(|l| l.contains('=') && !l.trim_start().starts_with('#'))
    {
        assert!(!dep.trim_start().starts_with("tauri-plugin"), "{dep}");
    }
    assert!(!manifest.contains("autostart") && !manifest.contains("updater"));
    // And no code that writes a launch agent.
    let sources = [
        read(&shell().join("src-tauri/src/main.rs")),
        read(&shell().join("src-tauri/src/commands.rs")),
        read(&shell().join("src-tauri/src/terminal_commands.rs")),
        read(&shell().join("src-tauri/src/update_commands.rs")),
    ]
    .join("\n");
    for needle in ["LaunchAgents", "SMAppService", "launchctl", "Login Items"] {
        assert!(!sources.contains(needle), "{needle}");
    }
}

#[test]
fn the_one_window_and_its_three_web_views_are_made_in_code_each_with_a_navigation_guard() {
    let main = read(&shell().join("src-tauri/src/main.rs"));
    assert!(
        !main.contains("WebviewWindowBuilder"),
        "main.rs makes a window"
    );
    let workspace = read(&shell().join("src-tauri/src/workspace.rs"));
    // One window; in it the Terminals page, the control page and the HQ web app.
    assert_eq!(workspace.matches("WindowBuilder::new").count(), 1);
    assert_eq!(workspace.matches("WebviewBuilder::new").count(), 3);
    assert_eq!(workspace.matches(".on_navigation(").count(), 3);
    assert_eq!(workspace.matches("NewWindowResponse::Deny").count(), 3);
    assert!(workspace.contains("app_page_allowed") && workspace.contains("navigation_allowed"));
    // Only the web app is External, and it is the only one with downloads and no capability.
    assert_eq!(workspace.matches("WebviewUrl::External").count(), 1);
    assert_eq!(workspace.matches("WebviewUrl::App").count(), 2);
    // Only the HQ web app lets the page see a file dropped on it (to attach it to a message). The
    // Terminals page keeps the shell's handler, which hands it the dropped paths.
    assert_eq!(workspace.matches(".disable_drag_drop_handler()").count(), 1);
    let web_app = workspace.split("WebviewUrl::External").nth(1).unwrap();
    assert!(web_app.contains(".disable_drag_drop_handler()"));
}

#[test]
fn the_control_window_loads_nothing_from_outside() {
    let ui = shell().join("ui");
    for name in ["index.html", "style.css"] {
        let text = read(&ui.join(name));
        assert!(
            !text.contains("http://") && !text.contains("https://"),
            "{name} names a remote URL"
        );
        assert!(!text.contains("@import"), "{name}");
    }
    let html = read(&ui.join("index.html"));
    assert!(
        !html.contains(" style="),
        "an inline style would need a CSP exception"
    );
    for tag in html.split("<script").skip(1) {
        let head = tag.split('>').next().unwrap();
        assert!(
            head.contains("src=\"main.js\""),
            "an inline or foreign script: <script{head}>"
        );
    }
    let mut sources = vec![read(&ui.join("src/main.ts"))];
    for entry in std::fs::read_dir(ui.join("src/hub")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "ts")
            && !path.to_string_lossy().ends_with(".test.ts")
        {
            sources.push(read(&path));
        }
    }
    for ts in sources {
        assert!(
            !ts.contains("innerHTML")
                && !ts.contains("insertAdjacentHTML")
                && !ts.contains("eval(")
        );
        assert!(
            !ts.contains("fetch(") && !ts.contains("XMLHttpRequest") && !ts.contains("WebSocket")
        );
    }
}

#[test]
fn the_terminals_window_loads_nothing_from_outside_and_builds_no_markup_from_text() {
    let ui = shell().join("ui");
    for name in ["terminals.html", "terminals.css"] {
        let text = read(&ui.join(name));
        assert!(
            !text.contains("http://") && !text.contains("https://"),
            "{name} names a remote URL"
        );
        assert!(!text.contains("@import"), "{name}");
    }
    let html = read(&ui.join("terminals.html"));
    assert!(
        !html.contains(" style="),
        "an inline style needs a CSP exception"
    );
    for tag in html.split("<script").skip(1) {
        let head = tag.split('>').next().unwrap();
        assert!(
            head.contains("src=\"terminals.js\""),
            "an inline or foreign script: <script{head}>"
        );
    }
    // What a terminal, a folder or the host says is text, never markup, and the page opens no
    // connection of its own: it only calls the app's commands.
    let mut sources = vec![
        read(&ui.join("src/terminals.ts")),
        read(&ui.join("src/terminals-tauri.ts")),
        read(&ui.join("src/update.ts")),
        read(&ui.join("src/update-tauri.ts")),
    ];
    for entry in std::fs::read_dir(ui.join("src/terminals")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "ts")
            && !path.to_string_lossy().ends_with(".test.ts")
        {
            sources.push(read(&path));
        }
    }
    for ts in sources {
        for banned in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "eval(",
            "new Function",
            "fetch(",
            "XMLHttpRequest",
            "WebSocket",
            "EventSource",
            "setAttribute('style'",
            "cssText",
        ] {
            assert!(!ts.contains(banned), "{banned} in a Terminals page source");
        }
    }
}

#[test]
fn the_app_asks_macos_for_the_local_network_with_a_reason() {
    let plist = read(&shell().join("src-tauri/Info.plist"));
    assert!(plist.contains("NSLocalNetworkUsageDescription"));
}

#[test]
fn programs_in_the_terminals_can_be_given_the_microphone() {
    // macOS charges the request to the app, so the app has to declare it for them.
    let plist = read(&shell().join("src-tauri/Info.plist"));
    assert!(plist.contains("NSMicrophoneUsageDescription"));
    let scripts = shell().join("../../scripts/desktop");
    let entitlements = read(&scripts.join("entitlements.plist"));
    assert!(entitlements.contains("com.apple.security.device.audio-input"));
    let sign = read(&scripts.join("sign-macos.sh"));
    assert!(sign.contains(r#"sign --entitlements "$entitlements" "$app""#));
    // The program that hears for a talk opens the microphone itself.
    assert!(sign.contains(r#"hq-voice) sign --entitlements "$entitlements" "$exe""#));
}

#[test]
fn the_app_is_named_agenthq_and_the_window_and_pages_carry_their_titles() {
    assert_eq!(conf()["productName"], "AgentHQ");
    let workspace = read(&shell().join("src-tauri/src/workspace.rs"));
    assert!(workspace.contains("model::TITLE"));
    assert_eq!(hq_desktop::workspace::TITLE, "AgentHQ");
    let html = read(&shell().join("ui/index.html"));
    assert!(html.contains("<title>Building</title>"));
}

#[test]
fn the_control_window_has_the_four_tabs_and_the_new_commands_are_granted() {
    let html = read(&shell().join("ui/index.html"));
    for tab in [
        "data-tab=\"computer\"",
        "data-tab=\"devices\"",
        "data-tab=\"helpers\"",
        "data-tab=\"rules\"",
    ] {
        assert!(html.contains(tab), "{tab}");
    }
    assert!(!html.contains("data-tab=\"host\"") && !html.contains("data-tab=\"claude\""));
    let build = read(&shell().join("src-tauri/build.rs"));
    for command in ["host_log", "host_unlock", "pick_program"] {
        assert!(build.contains(&format!("\"{command}\"")), "{command}");
    }
}

#[test]
fn the_ui_build_copies_the_shared_styles_and_fonts() {
    let build = read(&shell().join("scripts/build-ui.ts"));
    assert!(build.contains("aligned-ui.css") && build.contains("fonts"));
}

#[test]
fn the_docs_name_the_tabs() {
    let docs = read(&shell().join("../../docs/DESKTOP.md"));
    for tab in ["This computer", "Devices", "Helpers"] {
        assert!(docs.contains(tab), "{tab}");
    }
}

#[test]
fn the_desk_bar_window_can_call_nothing_shows_one_page_and_reads_no_other_key() {
    // No capability names the bar, and the app's configuration lists none for it: like the HQ web
    // view it can call no command.
    let dir = shell().join("src-tauri/capabilities");
    for entry in std::fs::read_dir(&dir).unwrap() {
        let text = read(&entry.unwrap().path());
        assert!(!text.contains("deskbar"), "a capability names the desk bar");
    }
    let bar = read(&shell().join("src-tauri/src/deskbar.rs"));
    // One window, from the proxy's page only, with its own navigation guard and no new windows.
    assert_eq!(bar.matches("WebviewWindowBuilder::new").count(), 1);
    assert_eq!(bar.matches("WebviewUrl::External").count(), 1);
    assert_eq!(bar.matches(".on_navigation(").count(), 1);
    assert!(bar.contains("deskbar::navigation_allowed") && bar.contains("NewWindowResponse::Deny"));
    // It shows the same page the proxy serves with the same sign-in, built in `Desktop`.
    assert!(bar.contains("desk_bar_url"));
    // The key is Carbon's own-combination hotkey: no event tap, no Accessibility check, no key monitor.
    let keys = read(&shell().join("src-tauri/src/hotkeys.rs"));
    assert!(keys.contains("RegisterEventHotKey"));
    assert_eq!(
        keys.matches("KEY_CODE_").count(),
        2,
        "one key, the space bar"
    );
    for banned in [
        "CGEventTap",
        "CGEventTapCreate",
        "AXIsProcessTrusted",
        "addGlobalMonitorForEvents",
        "addLocalMonitorForEvents",
        "IOHIDManager",
    ] {
        assert!(
            !bar.contains(banned) && !keys.contains(banned),
            "{banned} reads more than one key"
        );
    }
    // The bar is not a command or a plugin, and the menu item is wired to the model's constants.
    assert!(!bar.contains("#[tauri::command]"));
    let menu = read(&shell().join("src-tauri/src/menu.rs"));
    for wired in [
        "deskbar::MENU_ID",
        "deskbar::MENU_LABEL",
        "deskbar::MENU_ACCELERATOR",
    ] {
        assert!(menu.contains(wired), "the menu does not use {wired}");
    }
}

#[test]
fn the_talk_window_shows_only_the_bundled_page_and_ends_the_talk_when_it_closes() {
    let ui = shell().join("ui");
    for name in ["talk.html", "talk.css"] {
        let text = read(&ui.join(name));
        assert!(
            !text.contains("http://") && !text.contains("https://") && !text.contains("@import"),
            "{name} names something outside"
        );
        assert!(!text.contains(" style="), "{name} needs a CSP exception");
    }
    let html = read(&ui.join("talk.html"));
    assert_eq!(html.matches("<script").count(), 1);
    assert!(html.contains("src=\"talk.js\""));
    // What was heard, and what a model wrote, is text.
    for file in ["src/talk.ts", "src/talk/page.ts", "src/talk/state.ts"] {
        let ts = read(&ui.join(file));
        for banned in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "eval(",
            "new Function",
            "XMLHttpRequest",
            "WebSocket",
            "getUserMedia",
        ] {
            assert!(!ts.contains(banned), "{banned} in {file}");
        }
    }
    let window = read(&shell().join("src-tauri/src/talk_window.rs"));
    assert_eq!(window.matches("WebviewWindowBuilder::new").count(), 1);
    assert_eq!(window.matches("WebviewUrl::App").count(), 1);
    assert!(!window.contains("WebviewUrl::External"));
    assert!(window.contains("app_page_allowed") && window.contains("NewWindowResponse::Deny"));
    // Opening the window is not opening the microphone, and closing it closes that.
    let open = window.split("pub fn open(").nth(1).unwrap();
    let open = open.split("\n}\n").next().unwrap();
    assert!(!open.contains(".begin("));
    let close = window.split("fn close(").nth(1).unwrap();
    let close = close.split("\n}\n").next().unwrap();
    assert!(close.contains("act(Act::End)"));
}
