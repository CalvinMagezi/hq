//! A whole talk with every part real but the microphone and the speaker: an HQ that runs, a model in
//! Ollama, and the program that hears and speaks, fed recordings through its pretend microphone.
//! Run by hand, because it needs all of them:
//!
//! ```sh
//! HQ_TALK_HQ_PORT=5678 HQ_TALK_HQ_TOKEN=... HQ_TALK_MODELS=127.0.0.1:11434 \
//! HQ_TALK_VOICE=apps/voice/target/release/hq-voice HQ_TALK_PARTS=~/.hq/desktop/talk/parts \
//! HQ_TALK_SAY=ask.wav,work.wav,bye.wav \
//! cargo test -p hq-desktop --test live_talk -- --ignored --nocapture
//! ```
//!
//! `HQ_TALK_SAY` is what the person says, one 16 kHz mono recording a turn. Each is played once HQ has
//! gone quiet, and HQ gets time to finish the work it took on before the last one.
#![cfg(unix)]

use hq_core::config::{HqConfig, ShareModel};
use hq_desktop::talk::{Act, Push, Shown, Talks};
use hq_desktop::{Desktop, DesktopInit};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}, see the top of this file"))
}

/// The real program behind a script that also reads lines from a file, for its pretend microphone.
fn voice_with_a_pretend_microphone(dir: &Path) {
    let real = std::fs::canonicalize(var("HQ_TALK_VOICE")).unwrap();
    let extra = dir.join("extra");
    std::fs::write(&extra, "").unwrap();
    let script = format!(
        "#!/bin/bash\nexport HQ_VOICE_PRETEND=1\n{{ /usr/bin/tail -n +1 -f '{}' & /bin/cat; kill %1; }} | '{}' 2>>'{}'\n",
        extra.display(),
        real.display(),
        dir.join("voice.log").display()
    );
    let at = dir.join("hq-voice");
    std::fs::write(&at, script).unwrap();
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn play(dir: &Path, wav: &str) {
    let mut extra = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.join("extra"))
        .unwrap();
    let line = serde_json::json!({ "do": "hear", "wav": wav });
    writeln!(extra, "{line}").unwrap();
}

struct Room {
    from: UnboundedReceiver<Push>,
    began: Instant,
    /// Work handed over that has not come back.
    working: usize,
    /// Work that came back and was not told yet.
    untold: bool,
    telling: bool,
}

impl Room {
    /// Shows what happens until `wanted`, or for `secs`.
    async fn until(&mut self, secs: u64, wanted: impl Fn(&Shown) -> bool) -> Option<Shown> {
        let end = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            let next = tokio::time::timeout_at(end, self.from.recv()).await;
            let Push::Talk(shown) = next.ok()?? else {
                continue;
            };
            match &shown {
                Shown::Level { .. } | Shown::Partial { .. } => {}
                shown => self.say(&serde_json::to_string(shown).unwrap()),
            }
            match &shown {
                Shown::Handed { .. } => self.working += 1,
                Shown::News { .. } => {
                    self.working = self.working.saturating_sub(1);
                    self.untold = true;
                }
                Shown::Saying { .. } => self.telling = self.untold,
                _ if is_quiet(&shown) && self.telling => {
                    (self.untold, self.telling) = (false, false);
                }
                _ => {}
            }
            if wanted(&shown) {
                return Some(shown);
            }
        }
    }

    fn say(&self, what: &str) {
        println!("{:7.2}  {what}", self.began.elapsed().as_secs_f32());
    }
}

fn is_quiet(shown: &Shown) -> bool {
    serde_json::to_value(shown).unwrap()
        == serde_json::json!({ "show": "state", "state": "listening" })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a running HQ, Ollama, hq-voice and its parts; the command is at the top of the file"]
async fn a_whole_talk() {
    let dir = tempfile::tempdir().unwrap();
    let programs = dir.path().join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    voice_with_a_pretend_microphone(&programs);
    let home = dir.path().join("desktop");
    std::fs::create_dir_all(home.join("talk")).unwrap();
    let parts = std::fs::canonicalize(var("HQ_TALK_PARTS")).unwrap();
    std::os::unix::fs::symlink(parts, home.join("talk/parts")).unwrap();
    let choices = r#"{"voice":5,"listening":"earbuds"}"#;
    std::fs::write(home.join("talk/choices.json"), choices).unwrap();
    let mut config = HqConfig {
        ws_port: var("HQ_TALK_HQ_PORT").parse().unwrap(),
        web_auth_token: Some(var("HQ_TALK_HQ_TOKEN")),
        ..HqConfig::default()
    };
    config.bridge.share_model = Some(ShareModel {
        to: var("HQ_TALK_MODELS"),
        model: None,
    });
    let desktop = Desktop::open(DesktopInit {
        dir: home.clone(),
        bridge_key: dir.path().join("bridge.key"),
        config,
        app_dir: None,
        home: None,
        path_var: None,
        login_shell: None,
    })
    .unwrap();
    let (tell, shown) = unbounded_channel();
    let talks = Arc::new(Talks::new(
        &home,
        Some(programs.clone()),
        Arc::new(move |push| drop(tell.send(push))),
    ));
    let status = talks.status(&desktop).await;
    println!("{}", serde_json::to_string(&status).unwrap());
    let mut room = Room {
        from: shown,
        began: Instant::now(),
        working: 0,
        untold: false,
        telling: false,
    };
    talks.begin(&desktop).await.unwrap();
    let ready = |s: &Shown| matches!(s, Shown::Ready { .. });
    room.until(60, ready).await.expect("never ready");

    let say = var("HQ_TALK_SAY");
    let say: Vec<&str> = say.split(',').collect();
    for (i, wav) in say.iter().enumerate() {
        let last = i + 1 == say.len();
        while last && (room.working > 0 || room.untold) {
            room.until(60, is_quiet)
                .await
                .expect("the work never came back");
        }
        room.say(&format!("-- {wav}"));
        let wav = std::fs::canonicalize(wav).unwrap();
        play(&programs, wav.to_str().unwrap());
        if !last {
            room.until(60, is_quiet).await.expect("no answer");
        }
    }
    let over = |s: &Shown| matches!(s, Shown::Ended { .. });
    let ended = match room.until(20, over).await {
        Some(ended) => ended,
        None => {
            assert!(talks.act(Act::End), "it was over and did not say so");
            room.until(60, over).await.expect("no end")
        }
    };
    println!(
        "{}",
        serde_json::to_string(&talks.status(&desktop).await.usual).unwrap()
    );
    assert_eq!(
        serde_json::to_value(ended).unwrap(),
        serde_json::json!({ "show": "ended", "how": { "how": "saved" } })
    );
}
