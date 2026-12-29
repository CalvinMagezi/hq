//! The Windows backend against a real desktop: a small form is put up, read by name, filled,
//! pressed, typed into and pictured. It moves the pointer and types, so it is run on purpose.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{Value, json};

/// A form with a field named `Code` and an `Authorize` button that writes what the field holds.
const FORM: &str = r#"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$form = New-Object System.Windows.Forms.Form
$form.Text = 'HQ screen test'
$form.StartPosition = 'Manual'
$form.Location = New-Object System.Drawing.Point(60, 60)
$form.Size = New-Object System.Drawing.Size(420, 220)
$form.TopMost = $true
$box = New-Object System.Windows.Forms.TextBox
$box.AccessibleName = 'Code'
$box.Location = New-Object System.Drawing.Point(30, 40)
$box.Width = 340
# A plain text box has no select-all of its own here, so the form does it: this checks that Ctrl+A arrives.
$box.Add_KeyDown({ if ($_.Control -and $_.KeyCode -eq 'A') { $box.SelectAll(); $_.SuppressKeyPress = $true } })
$button = New-Object System.Windows.Forms.Button
$button.Text = 'Authorize'
$button.Location = New-Object System.Drawing.Point(30, 100)
$button.Size = New-Object System.Drawing.Size(140, 36)
$button.Add_Click({ [System.IO.File]::WriteAllText($env:HQ_TEST_OUT, $box.Text) })
$form.Controls.AddRange(@($box, $button))
$form.Add_Shown({ $form.Activate() })
[System.Windows.Forms.Application]::Run($form)
"#;

struct Form(Child);

impl Drop for Form {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn call(method: &str, params: Value) -> Value {
    hq_screen::call(method, &params).unwrap_or_else(|(code, why)| panic!("{method}: {code} {why}"))
}

/// The row of the screen list with this name, waited for while the form opens.
fn row(name: &str) -> Value {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let ui = call("screen.ui", json!({}));
        let rows = ui["elements"].as_array().cloned().unwrap_or_default();
        if let Some(found) = rows.iter().find(|r| r["name"] == name) {
            return found.clone();
        }
        assert!(Instant::now() < until, "no {name:?} on the screen: {ui}");
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn act(steps: Value) {
    let done = call("screen.act", json!({ "actions": steps }));
    assert!(done["done"].as_u64().is_some_and(|n| n > 0), "{done}");
}

fn written(out: &Path, want: &str) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let got = std::fs::read_to_string(out).unwrap_or_default();
        if got == want {
            return;
        }
        assert!(
            Instant::now() < until,
            "the form holds {got:?}, not {want:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
#[ignore = "moves the pointer and types on this desktop: cargo test -p hq-screen --test windows_desktop -- --ignored"]
fn a_form_is_read_filled_pressed_typed_into_and_pictured() {
    let out: PathBuf = std::env::temp_dir().join(format!("hq-screen-{}.txt", std::process::id()));
    let script = out.with_extension("ps1");
    std::fs::write(&script, FORM).unwrap();
    let _ = std::fs::remove_file(&out);
    let _form = Form(
        Command::new("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .env("HQ_TEST_OUT", &out)
            .spawn()
            .unwrap(),
    );

    let status = call("screen.status", json!({}));
    println!("status: {status}");
    assert_eq!(status["platform"], "windows");
    assert_eq!(status["can_look"], true, "{status}");
    assert_eq!(status["can_act"], true, "{status}");

    // A click on its title bar brings it to the front, where names are read. PowerShell can be
    // slow to put the window up, and one that opens late is not given the front, so the click is
    // made again until the field is listed.
    let width = status["displays"][0]["width"].as_f64().unwrap();
    let height = status["displays"][0]["height"].as_f64().unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        // Longer than a double click, which would maximise the window.
        std::thread::sleep(Duration::from_secs(2));
        act(json!([{ "type": "click", "x": 260.0 / width, "y": 75.0 / height }]));
        let ui = call("screen.ui", json!({}));
        let listed = ui["elements"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["name"] == "Code"));
        if listed || Instant::now() >= until {
            break;
        }
    }

    let field = row("Code");
    assert_eq!(field["role"], "field", "{field}");
    assert_eq!(row("Authorize")["role"], "button");

    // By name: filled and pressed, letters beyond English included.
    act(json!([
        { "type": "fill", "name": "Code", "text": "ab 12 ü€" },
        { "type": "press", "name": "Authorize" },
    ]));
    written(&out, "ab 12 ü€");

    // By position and keys: into the field, everything selected, typed over.
    act(json!([
        { "type": "click", "x": field["x"], "y": field["y"] },
        { "type": "key", "key": "a", "mods": ["ctrl"] },
        { "type": "type", "text": "Typed By Keys!" },
        { "type": "press", "name": "Authorize" },
    ]));
    written(&out, "Typed By Keys!");

    let look = call("screen.look", json!({ "max_width": 800 }));
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(look["jpeg_b64"].as_str().unwrap())
        .unwrap();
    let picture = image::load_from_memory(&jpeg).unwrap().into_rgb8();
    assert_eq!(u64::from(picture.width()), look["width"].as_u64().unwrap());
    let lit = picture
        .pixels()
        .filter(|p| p.0.iter().any(|c| *c > 60))
        .count();
    assert!(lit > picture.len() / 3 / 10, "the picture is all but black");
    if let Some(dir) = std::env::var_os("HQ_TEST_PICTURES") {
        std::fs::write(PathBuf::from(dir).join("windows-desktop.jpg"), &jpeg).unwrap();
    }

    let set = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            "Set-Clipboard -Value 'from the clipboard'",
        ])
        .status()
        .unwrap();
    assert!(set.success());
    let copied = call("screen.clipboard", json!({ "owner": true }));
    assert_eq!(copied["text"], "from the clipboard");

    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&script);
}
