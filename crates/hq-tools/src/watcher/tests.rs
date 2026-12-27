use std::collections::HashMap;
use std::sync::Mutex;

use hq_core::watch::{PageRead, WatchApps, WatchWeb};
use hq_db::watches::{self, Watch};

use super::*;

/// A web that serves what the test put there.
#[derive(Default)]
struct FakeWeb {
    pages: Mutex<HashMap<String, String>>,
    /// Addresses that answer "not modified" once a copy was read.
    cached: Mutex<Vec<String>>,
    down: Mutex<Vec<String>>,
}

impl FakeWeb {
    fn set(&self, url: &str, body: &str) {
        self.pages.lock().unwrap().insert(url.into(), body.into());
    }
}

impl WatchWeb for FakeWeb {
    fn page(&self, url: &str, etag: Option<&str>, _: Option<&str>) -> Result<PageRead, String> {
        if etag.is_some() && self.cached.lock().unwrap().iter().any(|u| u == url) {
            return Ok(PageRead {
                not_modified: true,
                ..PageRead::default()
            });
        }
        let text = self
            .pages
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .ok_or("HTTP 404")?;
        Ok(PageRead {
            text,
            etag: Some("v1".into()),
            ..PageRead::default()
        })
    }

    fn site(&self, url: &str) -> Result<bool, String> {
        Ok(!self.down.lock().unwrap().iter().any(|u| u == url))
    }
}

/// A connected app that answers what the test put there.
#[derive(Default)]
struct FakeApps {
    answer: Mutex<Value>,
}

impl WatchApps for FakeApps {
    fn read(&self, server: &str, _: &str, _: &Value) -> Result<Value, String> {
        match server {
            "hq_zoho" => Ok(self.answer.lock().unwrap().clone()),
            _ => Err(format!("no connected app is called `{server}`")),
        }
    }
}

struct Fixture {
    apps: Arc<FakeApps>,
    db: Arc<Database>,
    vault: tempfile::TempDir,
    web: Arc<FakeWeb>,
    senses: Arc<Senses>,
    tool: WatcherTool,
}

fn fixture() -> Fixture {
    let db = Arc::new(Database::open_memory().unwrap());
    let vault = tempfile::tempdir().unwrap();
    let web = Arc::new(FakeWeb::default());
    let apps = Arc::new(FakeApps::default());
    let senses = Arc::new(Senses {
        apps: apps.clone(),
        web: web.clone(),
        vault: vault.path().to_path_buf(),
        resolve: Arc::new(|_| bail!("no computer is paired")),
    });
    let tool = WatcherTool {
        db: db.clone(),
        senses: senses.clone(),
        chat: None,
    };
    Fixture {
        apps,
        db,
        vault,
        web,
        senses,
        tool,
    }
}

impl Fixture {
    async fn make(&self, args: Value) -> Result<Value> {
        let mut args = args;
        args["action"] = json!("create");
        self.tool.execute(args).await
    }

    fn only(&self) -> Watch {
        let open = watches::open(&self.db).unwrap();
        assert_eq!(open.len(), 1, "{open:?}");
        open[0].clone()
    }

    fn get(&self, id: &str) -> Watch {
        watches::get(&self.db, id).unwrap().unwrap()
    }

    /// Runs a pass as if `secs` had gone by since `id` was due.
    fn pass(&self, id: &str, secs: i64) -> Swept {
        let due = self.get(id).next_check_at;
        sweep(&self.db, &self.senses, due + secs).unwrap()
    }

    fn lines(&self) -> Vec<String> {
        self.db
            .with_conn(|c| {
                let mut stmt = c.prepare("SELECT line FROM watch_events ORDER BY id")?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .unwrap()
    }
}

#[tokio::test]
async fn a_page_change_counts_once_two_reads_agree_and_a_clock_never_does() {
    let f = fixture();
    f.web
        .set("https://example.com/p", "Prices\nBean: 10\nRead at 12:00");
    f.make(json!({"kind": "page", "url": "https://example.com/p", "title": "Prices"}))
        .await
        .unwrap();
    let w = f.only();

    // Only the clock moves: two reads never agree.
    for minute in 1..=3 {
        f.web.set(
            "https://example.com/p",
            &format!("Prices\nBean: 10\nRead at 12:0{minute}"),
        );
        assert_eq!(f.pass(&w.id, 0).fired, 0);
    }

    f.web
        .set("https://example.com/p", "Prices\nBean: 12\nRead at 12:05");
    assert_eq!(f.pass(&w.id, 0).fired, 0, "one read is not enough");
    f.web
        .set("https://example.com/p", "Prices\nBean: 12\nRead at 12:06");
    assert_eq!(f.pass(&w.id, 0).fired, 1);
    let done = f.get(&w.id);
    assert_eq!(done.status, watches::DONE);
    let lines = f.lines();
    assert!(
        lines[0].starts_with("Prices: the page changed"),
        "{lines:?}"
    );
    assert!(!lines[0].contains("Bean"), "no page text in the line");
}

#[tokio::test]
async fn an_unchanged_reply_confirms_a_change_that_was_waiting() {
    let f = fixture();
    f.web.set("https://example.com/p", "one");
    f.make(json!({"kind": "page", "url": "https://example.com/p"}))
        .await
        .unwrap();
    let w = f.only();
    f.web.set("https://example.com/p", "one\ntwo");
    assert_eq!(f.pass(&w.id, 0).fired, 0);
    f.web
        .cached
        .lock()
        .unwrap()
        .push("https://example.com/p".into());
    assert_eq!(f.pass(&w.id, 0).fired, 1);
}

#[tokio::test]
async fn a_phrase_that_is_already_there_is_refused_and_one_that_appears_fires() {
    let f = fixture();
    f.web
        .set("https://example.com/j", "Applications are closed");
    let err = f
        .make(json!({"kind": "page", "url": "https://example.com/j", "when": "appears", "phrase": "closed"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("already"), "{err}");
    assert!(watches::open(&f.db).unwrap().is_empty());

    f.make(json!({"kind": "page", "url": "https://example.com/j", "when": "appears", "phrase": "Now  Open"}))
        .await
        .unwrap();
    let w = f.only();
    f.web
        .set("https://example.com/j", "Applications are now open");
    assert_eq!(f.pass(&w.id, 0).fired, 1);
}

#[tokio::test]
async fn a_site_is_down_after_three_looks_and_says_when_it_is_back() {
    let f = fixture();
    f.make(json!({"kind": "site", "url": "https://example.com"}))
        .await
        .unwrap();
    let w = f.only();
    f.web
        .down
        .lock()
        .unwrap()
        .push("https://example.com".into());
    assert_eq!(f.pass(&w.id, 0).fired, 0);
    assert_eq!(f.pass(&w.id, 0).fired, 0);
    assert_eq!(f.pass(&w.id, 0).fired, 1);
    assert_eq!(f.pass(&w.id, 0).fired, 0, "said once");
    f.web.down.lock().unwrap().clear();
    assert_eq!(f.pass(&w.id, 0).fired, 1);
    assert_eq!(
        f.get(&w.id).status,
        watches::WATCHING,
        "a site watch repeats"
    );
    assert_eq!(f.lines().len(), 2);
}

#[tokio::test]
async fn a_note_watch_sees_a_write() {
    let f = fixture();
    std::fs::create_dir_all(f.vault.path().join("Projects")).unwrap();
    f.make(json!({"kind": "note", "path": "Projects"}))
        .await
        .unwrap();
    let w = f.only();
    assert_eq!(f.pass(&w.id, 0).fired, 0);
    std::fs::write(f.vault.path().join("Projects/a.md"), "hello").unwrap();
    assert_eq!(f.pass(&w.id, 0).fired, 1);
}

#[tokio::test]
async fn a_deadline_and_an_end_are_each_said_once() {
    let f = fixture();
    f.web.set("https://example.com/p", "one");
    f.make(json!({"kind": "page", "url": "https://example.com/p", "title": "Reply", "days": 2}))
        .await
        .unwrap();
    let w = f.only();
    f.db.with_conn(|c| {
        c.execute("UPDATE watches SET deadline_at = created_at + 100", [])?;
        Ok(())
    })
    .unwrap();
    sweep(&f.db, &f.senses, w.created_at + 101).unwrap();
    sweep(&f.db, &f.senses, w.created_at + 102).unwrap();
    assert_eq!(f.lines().len(), 1);
    assert!(f.lines()[0].contains("has not happened"), "{:?}", f.lines());
    assert_eq!(sweep(&f.db, &f.senses, w.expires_at).unwrap().ended, 1);
    assert_eq!(f.get(&w.id).status, watches::EXPIRED);
    assert_eq!(f.lines().len(), 2);
}

#[tokio::test]
async fn a_message_watch_waits_for_the_phone_and_only_then_can_fire() {
    let f = fixture();
    let out = f
        .make(json!({"kind": "sms", "from": "Bank", "then": "Add it to the sheet", "repeat": true}))
        .await
        .unwrap();
    assert_eq!(out["status"], "waiting_phone");
    let w = f.only();
    let now = w.created_at;
    assert!(!phone_fired(&f.db, &w.id, now).unwrap(), "not armed yet");
    assert!(watches::arm(&f.db, &w.id, now).unwrap());
    assert!(phone_fired(&f.db, &w.id, now + 100).unwrap());
    assert!(!phone_fired(&f.db, &w.id, now + 101).unwrap(), "too soon");
    assert!(phone_fired(&f.db, &w.id, now + 200).unwrap());

    let then = watches::claim_then(&f.db).unwrap().unwrap();
    let prompt = then_prompt(&f.get(&then.watch_id)).unwrap();
    assert!(prompt.contains("Add it to the sheet"), "{prompt}");
    assert!(prompt.contains("stays on the owner's phone"), "{prompt}");
}

#[tokio::test]
async fn a_watch_made_in_a_topic_chat_says_it_there() {
    let mut f = fixture();
    let topic =
        f.db.with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let by = hq_db::topics::store::NameSource::Owner;
            hq_db::topics::store::create(c, &main, "Cattle farm", by, None)?;
            Ok(hq_db::topics::chat::open(c, "cattle-farm")?
                .unwrap()
                .thread_id)
        })
        .unwrap();
    f.tool.chat = Some(topic.clone());
    f.make(json!({"kind": "sms", "from": "Bank"}))
        .await
        .unwrap();
    let w = f.only();
    assert_eq!(w.owner_thread.as_deref(), Some(topic.as_str()));
    assert!(watches::arm(&f.db, &w.id, w.created_at).unwrap());
    assert!(phone_fired(&f.db, &w.id, w.created_at + 100).unwrap());
    let said = |thread: &str| {
        f.db.with_conn(|c| hq_db::chat::get_messages(c, thread, 10))
            .unwrap()
            .len()
    };
    let main = f.db.with_conn(hq_db::chat::main_thread).unwrap();
    assert_eq!((said(&topic), said(&main.thread_id)), (1, 0));
}

#[tokio::test]
async fn the_server_never_lets_the_phone_fire_a_watch_of_its_own() {
    let f = fixture();
    f.make(json!({"kind": "site", "url": "https://example.com"}))
        .await
        .unwrap();
    let w = f.only();
    assert!(!phone_fired(&f.db, &w.id, w.created_at + 100).unwrap());
}

#[tokio::test]
async fn an_unreadable_address_is_refused_and_a_twin_is_not_made() {
    let f = fixture();
    let err = f
        .make(json!({"kind": "page", "url": "https://example.com/missing"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("404"), "{err}");
    f.make(json!({"kind": "battery", "when": "low", "level": 15}))
        .await
        .unwrap();
    let again = f
        .make(json!({"kind": "battery", "when": "low", "level": 15}))
        .await
        .unwrap();
    assert!(again["note"].as_str().unwrap().starts_with("Already"));
    let id = f.only().short_ref().to_string();
    let out = f
        .tool
        .execute(json!({"action": "stop", "id": id}))
        .await
        .unwrap();
    assert_eq!(out["stopped"].as_array().unwrap().len(), 1);
    assert!(watches::open(&f.db).unwrap().is_empty());
}

#[tokio::test]
async fn mail_with_the_computer_asleep_is_kept_and_compared_later() {
    let f = fixture();
    let out = f
        .make(json!({"kind": "mail", "query": "from:someone@example.com"}))
        .await
        .unwrap();
    assert!(out["warning"].as_str().unwrap().contains("could not check"));
    let w = f.only();
    assert_eq!(f.pass(&w.id, 0).fired, 0);
    assert!(f.get(&w.id).failing_since.is_some());
    // A day of failures is worth one line.
    let w = f.get(&w.id);
    let later = w.failing_since.unwrap() + 24 * 60 * 60 + 1;
    sweep(&f.db, &f.senses, later.max(w.next_check_at)).unwrap();
    assert_eq!(f.lines().len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn new_mail_fires_once_for_what_was_not_there_before() {
    use std::os::unix::fs::PermissionsExt;

    use crate::agent_host::scripted::ScriptedHost;

    let dir = tempfile::tempdir().unwrap();
    let script =
        "#!/bin/sh\nd=\"$(dirname \"$0\")\"\n[ \"$1\" = exec ] || exit 0\ncat \"$d/mail.json\"\n";
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let inbox = |ids: &[&str]| {
        let list: Vec<Value> = ids.iter().map(|i| json!({"id": i})).collect();
        let stdout = json!({ "messages": list }).to_string();
        let outcome = json!({"program": "gws", "exit_code": 0, "stdout": stdout});
        std::fs::write(
            dir.path().join("mail.json"),
            json!({"id": "1", "result": outcome}).to_string(),
        )
        .unwrap();
    };
    inbox(&["a"]);

    let db = Arc::new(Database::open_memory().unwrap());
    let binary = path.clone();
    let senses = Arc::new(Senses {
        apps: Arc::new(FakeApps::default()),
        web: Arc::new(FakeWeb::default()),
        vault: dir.path().to_path_buf(),
        resolve: Arc::new(move |_| Ok(Arc::new(ScriptedHost::new(binary.clone())) as _)),
    });
    let tool = WatcherTool {
        db: db.clone(),
        senses: senses.clone(),
        chat: None,
    };
    tool.execute(json!({"action": "create", "kind": "mail", "query": "is:unread"}))
        .await
        .unwrap();
    let w = watches::open(&db).unwrap().remove(0);
    assert_eq!(sweep(&db, &senses, w.next_check_at).unwrap().fired, 0);
    inbox(&["b", "a"]);
    let due = watches::get(&db, &w.id).unwrap().unwrap().next_check_at;
    assert_eq!(sweep(&db, &senses, due).unwrap().fired, 1);
}

#[tokio::test]
async fn a_passwords_watch_speaks_once_of_a_file_that_newly_holds_one() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let (ssh, answer) = (dir.path().join("ssh"), dir.path().join("answer"));
    let script = format!("#!/bin/sh\ncat > /dev/null\ncat {}\n", answer.display());
    std::fs::write(&ssh, script).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (old, new) = ("00000000000000aa", "ffffffffffffffbb");
    let holds = |marks: &[(&str, u32)], finished: bool| {
        let reply = json!({ "result": { "files": [], "marks": marks, "finished": finished } });
        std::fs::write(&answer, format!("{reply}\n")).unwrap();
    };
    let db = Arc::new(Database::open_memory().unwrap());
    let senses = Arc::new(Senses {
        apps: Arc::new(FakeApps::default()),
        web: Arc::new(FakeWeb::default()),
        vault: dir.path().to_path_buf(),
        resolve: Arc::new(move |_| {
            Ok(
                Arc::new(crate::agent_host::NativeBackend::remote_with_program(
                    "laptop",
                    "me@example.com",
                    None,
                    None,
                    "hq host gate",
                    None,
                    ssh.to_str().unwrap(),
                )) as _,
            )
        }),
    });
    let tool = WatcherTool {
        db: db.clone(),
        senses: senses.clone(),
        chat: None,
    };
    let create =
        json!({ "action": "create", "kind": "passwords", "path": "~/Documents", "host": "laptop" });
    // A first look cut short would make old files news later.
    holds(&[(old, 1)], false);
    let refused = tool.execute(create.clone()).await.unwrap_err().to_string();
    assert!(refused.contains("too large"), "{refused}");
    holds(&[(old, 1)], true);
    let made = tool.execute(create).await.unwrap();
    assert!(
        made["already_there"]
            .as_str()
            .unwrap()
            .contains("today: 1."),
        "{made}"
    );
    assert_eq!(
        (&made["repeats"], &made["checks_every_minutes"]),
        (&json!(true), &json!(1440))
    );

    let pass = || {
        let w = watches::open(&db).unwrap().remove(0);
        sweep(&db, &senses, w.next_check_at).unwrap().fired
    };
    assert_eq!(pass(), 0, "what was there is not news");
    holds(&[(new, 1), (old, 2)], true);
    assert_eq!(pass(), 1);
    assert_eq!(pass(), 0, "said once");
    // A look cut short does not make the files it missed new again, and does not pass for a whole one.
    holds(&[], false);
    assert_eq!(pass(), 0);
    let trouble = watches::open(&db).unwrap().remove(0).last_error;
    assert!(trouble.unwrap().contains("too large"));
    holds(&[(new, 1), (old, 1)], true);
    assert_eq!(pass(), 0);
    let said: String = db
        .with_conn(|c| Ok(c.query_row("SELECT title || body FROM value_items", [], |r| r.get(0))?))
        .unwrap();
    assert!(said.contains("2 files with a new password"), "{said}");
}

/// A Zoho-shaped answer from a server that runs other tools.
fn inbox(ids: &[&str]) -> Value {
    let items: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "messageId": id, "subject": "Invoice", "folderId": "9" }))
        .collect();
    json!({ "status": "success", "headers": { "x": [{ "id": "changes" }] },
            "data": { "status": { "code": 200 }, "data": items } })
}

#[tokio::test(flavor = "multi_thread")]
async fn new_mail_in_a_connected_app_fires_once_and_says_no_mail_text() {
    let f = fixture();
    *f.apps.answer.lock().unwrap() = inbox(&["1", "2"]);
    let made = f
        .tool
        .execute(json!({
            "action": "create", "kind": "connected", "server": "hq_zoho",
            "tool": "ZohoMCP_executeTool",
            "input": "{\"body\": {\"tool_name\": \"ZohoMail_listEmails\"}}",
            "title": "Zoho inbox", "repeat": true,
        }))
        .await
        .unwrap();
    assert_eq!(
        made["waiting_for"],
        "something new appears in Zoho (list emails)"
    );
    assert_eq!(made["checks_every_minutes"], 10);
    let now = chrono::Utc::now().timestamp();

    assert_eq!(sweep(&f.db, &f.senses, now + 700).unwrap().fired, 0);
    *f.apps.answer.lock().unwrap() = inbox(&["3", "1", "2"]);
    assert_eq!(sweep(&f.db, &f.senses, now + 1400).unwrap().fired, 1);
    assert_eq!(sweep(&f.db, &f.senses, now + 2100).unwrap().fired, 0);

    let w = watches::open(&f.db).unwrap().remove(0);
    assert_eq!(w.fired_count, 1);
    assert!(!w.state.contains("Invoice"), "only ids are kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connected_call_that_lists_nothing_or_is_refused_is_not_watched() {
    let f = fixture();
    for (answer, why) in [
        (json!({ "text": "ok" }), "no list of items"),
        (
            json!({ "status": "failure", "data": { "message": "bad account" } }),
            "refused the call",
        ),
    ] {
        *f.apps.answer.lock().unwrap() = answer;
        let err = f
            .tool
            .execute(json!({
                "action": "create", "kind": "connected", "server": "hq_zoho",
                "tool": "ZohoMail_listEmails",
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains(why), "{err}");
    }
    assert!(watches::open(&f.db).unwrap().is_empty());
}

#[tokio::test]
async fn the_running_list_holds_watches_and_routines_and_stops_each() {
    let f = fixture();
    f.web
        .set("https://example.com/terms", "Term dates to follow");
    f.tool
        .execute(json!({ "action": "create", "kind": "page", "url": "https://example.com/terms" }))
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    let rule = crate::routines::schedule::Schedule::Every { minutes: 60 };
    hq_db::routines::create(
        &f.db,
        &hq_db::routines::NewRoutine {
            title: "Check the post",
            prompt: "Say if anything came",
            schedule: &rule.to_json(),
            tz: "UTC",
            notes_path: None,
            expires_at: None,
        },
        now,
    )
    .unwrap();

    let all = running::running(&f.db, now).unwrap();
    let sources: Vec<_> = all.iter().map(|r| r.source).collect();
    assert_eq!(sources, [running::WATCH, running::ROUTINE]);
    assert_eq!(all[1].about, "every hour");
    let listed = f.tool.execute(json!({ "action": "list" })).await.unwrap();
    assert_eq!(listed["also_running"][0]["title"], "Check the post");

    assert!(!running::stop(&f.db, running::WATCH, &all[1].id, now).unwrap());
    for r in &all {
        assert!(running::stop(&f.db, r.source, &r.id, now).unwrap());
    }
    assert!(running::running(&f.db, now).unwrap().is_empty());
}
