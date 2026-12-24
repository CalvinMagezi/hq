use super::*;
use crate::agent_host::test_computer::Computer;

/// A computer, HQ's vault, and folders standing in for the owner's own on that computer.
struct Bench {
    computer: Computer,
    vault: tempfile::TempDir,
    copies: tempfile::TempDir,
}

impl Bench {
    fn new() -> Self {
        Self {
            computer: Computer::start(),
            vault: tempfile::tempdir().unwrap(),
            copies: tempfile::tempdir().unwrap(),
        }
    }

    /// A path on the computer, with links followed as the host answers it.
    fn on(&self, name: &str) -> String {
        let root = self.computer.path().canonicalize().unwrap();
        root.join(name).to_string_lossy().into_owned()
    }

    fn run(&self, args: &Value) -> Result<Value> {
        run(
            &self.computer.host(),
            self.vault.path(),
            self.copies.path(),
            args,
            false,
        )
    }

    fn attach(&self, rel: &str, bytes: &[u8]) {
        let file = self.vault.path().join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
}

fn get(path: &str) -> Value {
    json!({ "action": "get", "host": "laptop", "path": path })
}

fn put(file: &str, path: &str) -> Value {
    json!({ "action": "put", "host": "laptop", "file": file, "path": path })
}

fn refused(result: Result<Value>) -> String {
    format!("{:#}", result.expect_err("expected a refusal"))
}

#[test]
fn a_picture_comes_into_the_vault_and_is_shown() {
    let b = Bench::new();
    image::RgbImage::from_pixel(2000, 1000, image::Rgb([10, 90, 200]))
        .save(b.on("board.png"))
        .unwrap();
    let out = b.run(&get(&b.on("board.png"))).unwrap();
    let saved = out["saved_as"].as_str().unwrap();
    assert!(
        saved.starts_with("_media/computers/") && saved.ends_with("/board.png"),
        "{saved}"
    );
    assert_eq!(
        std::fs::read(b.vault.path().join(saved)).unwrap(),
        std::fs::read(b.on("board.png")).unwrap()
    );
    let shown = out[hq_tool_api::pictures::KEY][0].as_str().unwrap();
    assert_eq!(image::open(shown).unwrap().width(), 1280, "scaled down");

    let again = b.run(&get(&b.on("board.png"))).unwrap();
    assert!(
        again["saved_as"]
            .as_str()
            .unwrap()
            .ends_with("/board-2.png"),
        "nothing in the vault is written over: {again}"
    );
}

#[test]
fn a_file_of_many_pieces_goes_there_and_back_whole() {
    let b = Bench::new();
    let firmware: Vec<u8> = (0..900_001u32).map(|i| (i % 253) as u8).collect();
    b.attach("_media/web/2026-01-01/firmware.bin", &firmware);
    let sent = b
        .run(&put("_media/web/2026-01-01/firmware.bin", &b.on("")))
        .unwrap();
    assert_eq!(sent["path"], json!(b.on("firmware.bin")));
    assert_eq!(sent["replaced"], false);
    assert_eq!(std::fs::read(b.on("firmware.bin")).unwrap(), firmware);

    let back = b.run(&get(&b.on("firmware.bin"))).unwrap();
    assert!(back.get(hq_tool_api::pictures::KEY).is_none());
    let saved = b.vault.path().join(back["saved_as"].as_str().unwrap());
    assert_eq!(std::fs::read(saved).unwrap(), firmware);
}

#[test]
fn a_file_that_is_there_is_replaced_only_with_replace() {
    let b = Bench::new();
    b.attach("notes.txt", b"new");
    std::fs::write(b.on("notes.txt"), "old").unwrap();
    let mut args = put("notes.txt", &b.on("notes.txt"));
    assert!(refused(b.run(&args)).contains("is there already"));
    assert_eq!(std::fs::read(b.on("notes.txt")).unwrap(), b"old");
    assert!(asks(&args).is_none());
    args["replace"] = json!(true);
    assert!(asks(&args).is_some());
    assert_eq!(b.run(&args).unwrap()["replaced"], true);
    assert_eq!(std::fs::read(b.on("notes.txt")).unwrap(), b"new");
}

#[test]
fn an_empty_file_moves_too() {
    let b = Bench::new();
    b.attach("empty.txt", b"");
    b.run(&put("empty.txt", &b.on("empty.txt"))).unwrap();
    assert_eq!(std::fs::read(b.on("empty.txt")).unwrap(), b"");
    assert_eq!(b.run(&get(&b.on("empty.txt"))).unwrap()["bytes"], 0);
}

#[test]
fn a_link_is_judged_by_where_it_leads() {
    let b = Bench::new();
    std::fs::create_dir(b.on(".ssh")).unwrap();
    std::fs::write(b.on(".ssh/known"), "k").unwrap();
    std::os::unix::fs::symlink(b.on(".ssh/known"), b.on("photo.png")).unwrap();
    std::os::unix::fs::symlink(b.on(".ssh"), b.on("inbox")).unwrap();
    assert!(refused(b.run(&get(&b.on("photo.png")))).contains("not brought into the chat"));

    b.attach("a.txt", b"x");
    let through = refused(b.run(&put("a.txt", &b.on("inbox/a.txt"))));
    assert!(
        through.contains("Nothing was written") && through.contains(".ssh"),
        "{through}"
    );
    // A yes to one place is not a yes to the place a link there leads to.
    let mut approved = put("a.txt", &b.on("inbox/a.txt"));
    approved["replace"] = json!(true);
    assert!(refused(b.run(&approved)).contains("Nothing was written"));
    assert!(!Path::new(&b.on(".ssh/a.txt")).exists());
    // Named as it is, on a card, it goes there.
    let named = put("a.txt", &b.on(".ssh/a.txt"));
    assert!(asks(&named).is_some());
    b.run(&named).unwrap();
    assert!(Path::new(&b.on(".ssh/a.txt")).exists());
}

#[test]
fn hqs_own_private_folders_and_paths_out_of_the_vault_are_not_sent() {
    let b = Bench::new();
    b.attach("_system/secret.txt", b"x");
    for file in ["_system/secret.txt", "/etc/hosts", "none.txt"] {
        refused(b.run(&put(file, &b.on("x.txt"))));
        assert!(!Path::new(&b.on("x.txt")).exists(), "{file}");
    }
}

#[test]
fn a_new_file_in_the_owners_own_folders_asks_nobody() {
    for path in [
        "~/Downloads",
        "~",
        "~/projects/blink/firmware.bin",
        "/Users/example/Desktop/a.png",
        "/home/example/lab/a.bin",
        "/tmp/a.bin",
        "/Volumes/CARD/config.txt",
        "/sdcard/Download/a.apk",
    ] {
        assert_eq!(asks(&put("a.bin", path)), None, "{path}");
    }
    assert_eq!(asks(&get("/etc/hosts")), None);
}

#[test]
fn writing_where_programs_and_settings_live_asks() {
    for path in [
        "~/.zshrc",
        "~/.config/autostart/a.desktop",
        "~/Library/LaunchAgents/a.plist",
        "/Users/example/Library/LaunchAgents",
        "~/bin/git",
        "~/go/bin/tool",
        "/usr/local/bin/tool",
        "/etc/hosts",
        "/Applications/A.app/x",
        "~/project/.git/hooks/pre-commit",
        "~/project/.env",
        "/Users",
        "/",
    ] {
        assert!(asks(&put("a.bin", path)).is_some(), "{path}");
    }
    assert!(
        asks(&put("Notes/.zshrc", "~")).is_some(),
        "the name it lands under counts"
    );
}

#[test]
fn keys_logins_and_browser_data_are_never_brought_in() {
    for path in [
        "~/.ssh/id_ed25519",
        "~/project/.env",
        "~/.mozilla/firefox/x/logins.json",
        "~/.local/share/keyrings/login",
        "/Users/example/Library/Application Support/Browser/Default/Cookies",
        "/Users/example/Library/Messages/chat.db",
    ] {
        assert!(refusal(&get(path)).is_some(), "{path}");
    }
    for path in [
        "~/Desktop/shot.png",
        "/Users/example/Library/Logs/build.log",
        "/var/log/system.log",
        "~/lab/serial.log",
    ] {
        assert_eq!(refusal(&get(path)), None, "{path}");
    }
}

#[test]
fn a_call_that_is_not_clear_is_refused() {
    for args in [
        json!({ "action": "delete", "host": "laptop", "path": "~/a" }),
        json!({ "action": "get", "path": "~/a" }),
        get("notes.txt"),
        get("~/a/../../b"),
        json!({ "action": "put", "host": "laptop", "path": "~/a" }),
        json!({ "action": "get", "host": "laptop", "path": "~/a", "team": "x" }),
    ] {
        assert!(refusal(&args).is_some(), "{args}");
    }
}

#[tokio::test]
async fn nothing_is_written_without_the_marker_for_these_exact_words() {
    let tool = HostFileTool::new(PathBuf::from("/nowhere"));
    let args = put("a.bin", "~/a.bin");
    let e = tool.execute(args.clone()).await.unwrap_err().to_string();
    assert!(e.contains("Nothing was written"), "{e}");
    let mut moved = args.clone();
    moved[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&args));
    assert!(authorised(&moved));
    moved["path"] = json!("~/b.bin");
    assert!(!authorised(&moved));
}

#[test]
fn a_name_from_a_computer_is_safe_in_the_vault() {
    assert_eq!(vault_name("/x/Screen shot 1.png"), "Screen shot 1.png");
    assert_eq!(vault_name("/x/.hidden"), "hidden");
    assert_eq!(vault_name("/x/a`b\"c.png"), "a_b_c.png");
    assert_eq!(vault_name("/x/..."), "file");
}

/// The owner's Skip permissions switch opens these too, by name and through a link.
#[tokio::test]
async fn with_permissions_skipped_no_file_of_the_owners_is_closed() {
    let key = get("~/.ssh/config");
    assert!(refusal(&key).is_some());
    let through = hq_tool_api::skip_permissions::scoped(true, async { refusal(&key) });
    assert_eq!(through.await, None);
}
