use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// A vault with one report, and a server of its own: both lists of servers are process wide.
struct Rig {
    vault: tempfile::TempDir,
    db: Arc<Database>,
    tool: String,
}

impl Rig {
    fn new(server: &str) -> Self {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("Notebooks")).unwrap();
        std::fs::write(vault.path().join("Notebooks/report.txt"), "harvest is in").unwrap();
        connected::add_server(server);
        set_vault(server, vault.path());
        Self {
            vault,
            db: Arc::new(Database::open_memory().unwrap()),
            tool: format!("{server}_call"),
        }
    }

    fn around(&self) -> Around {
        Around {
            vault: self.vault.path().to_path_buf(),
            db: Some(self.db.clone()),
        }
    }

    fn facts(&self, args: &Value) -> Option<String> {
        card_facts(&self.db, &self.tool, args).unwrap()
    }

    /// The call, answered by the server with `answer`.
    fn run(&self, args: &Value, answer: Value) -> Value {
        let around = self.around();
        let outgoing = around.outgoing(&self.tool, args).unwrap();
        around
            .after(&self.tool, None, args, outgoing, Ok(answer))
            .unwrap()
    }
}

fn upload() -> Value {
    json!({"tool": "upload_attachment", "args": {"attachments": [
        {"fileName": "report.txt", "content": {"$hq_file": "Notebooks/report.txt"}}
    ]}})
}

fn send(handle: &str) -> Value {
    json!({"tool": "send_mail", "args": {
        "toAddress": "Sam <sam@example.com>",
        "subject": "The harvest",
        "attachments": [{"attachmentPath": handle, "attachmentName": "summary.txt"}]
    }})
}

#[test]
fn the_card_names_the_vault_file_and_binds_its_bytes() {
    let rig = Rig::new("cw_bind");
    let args = upload();
    let facts = rig.facts(&args).unwrap();
    assert!(
        facts.contains("Attachment: report.txt | Notebooks/report.txt | 13"),
        "{facts}"
    );
    let held = pinned(&args, &facts);
    let pin = &held["args"]["attachments"][0]["content"][files::PIN];
    assert_eq!(pin.as_str().unwrap().len(), 64, "{held}");

    std::fs::write(rig.vault.path().join("Notebooks/report.txt"), "other words").unwrap();
    assert_ne!(rig.facts(&args).unwrap(), facts);
    assert!(rig.around().outgoing(&rig.tool, &held).is_err());
}

#[test]
fn a_send_of_an_uploaded_file_shows_which_vault_file_it_is() {
    let rig = Rig::new("cw_handle");
    let answer = json!({"data": [{"attachmentName": "report.txt", "storeName": "store-0001",
        "attachmentPath": "/mail/uploads/abc123"}]});
    rig.run(&upload(), answer);
    let facts = rig.facts(&send("/mail/uploads/abc123")).unwrap();
    assert_eq!(facts, "Attachment: summary.txt | Notebooks/report.txt | 13");
    // A handle HQ never saw is listed as unknown, not left out.
    let facts = rig.facts(&send("/mail/uploads/somewhere-else")).unwrap();
    assert_eq!(facts, "Attachment: summary.txt | - | -");
}

#[test]
fn the_same_send_again_says_who_already_did_it() {
    let rig = Rig::new("cw_twice");
    let args = json!({"tool": "send_mail", "args": {
        "toAddress": "sam@example.com", "subject": "The harvest", "content": "hello"
    }});
    assert_eq!(rig.facts(&args), None);
    rig.run(&args, json!({"status": "sent"}));
    let again = json!({"tool": "send_mail", "args": {
        "toAddress": "Sam <SAM@example.com>", "subject": "Re: the harvest", "content": "hi again"
    }});
    let facts = rig.facts(&again).unwrap();
    assert!(
        facts.starts_with("Already done: HQ did \u{201c}send a mail in Cw test twice\u{201d}")
            || facts.starts_with("Already done: HQ did"),
        "{facts}"
    );
    assert!(facts.contains("to sam@example.com"), "{facts}");
    // Somebody else, or another subject, is not the same send.
    let other = json!({"tool": "send_mail", "args": {
        "toAddress": "lee@example.com", "subject": "The harvest"
    }});
    assert_eq!(rig.facts(&other), None);
}

#[test]
fn a_look_is_not_written_down_and_a_failed_send_does_not_count_as_done() {
    let rig = Rig::new("cw_log");
    rig.run(
        &json!({"tool": "list_mail", "args": {}}),
        json!({"data": []}),
    );
    let args = json!({"tool": "send_mail", "args": {"toAddress": "a@example.com", "subject": "x"}});
    let around = rig.around();
    let outgoing = around.outgoing(&rig.tool, &args).unwrap();
    let failed = around.after(
        &rig.tool,
        None,
        &args,
        outgoing,
        Err(anyhow::anyhow!("the server said no")),
    );
    assert!(failed.is_err());
    let rows = rig.db.with_conn(|c| store::recent(c, 1, 10)).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].ok);
    assert_eq!(rig.facts(&args), None);
}

#[test]
fn a_picture_in_an_answer_is_saved_and_shown() {
    let rig = Rig::new("cw_picture");
    let mut png = Vec::new();
    image::RgbImage::from_pixel(8, 8, image::Rgb([20, 120, 40]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let answer = json!({"files": [{"data": STANDARD.encode(&png), "mimeType": "image/png",
        "name": "leaf.png"}]});
    let out = rig.run(&json!({"tool": "get_photo", "args": {}}), answer);
    let saved = out["files"][0]["saved_file"].as_str().unwrap();
    assert!(rig.vault.path().join(saved).is_file(), "{out}");
    assert_eq!(
        out[hq_tool_api::pictures::KEY].as_array().unwrap().len(),
        1,
        "{out}"
    );
}

#[test]
fn a_file_that_cannot_be_sent_is_refused_before_anyone_is_asked() {
    let rig = Rig::new("cw_check");
    let args = json!({"tool": "upload_attachment", "args": {
        "content": {"$hq_file": "_data/vault.db"}
    }});
    assert!(rig.around().check(&args).is_err());
    assert!(rig.around().check(&upload()).is_ok());
}
