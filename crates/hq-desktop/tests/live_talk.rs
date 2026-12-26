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

use hq_core::config::HqConfig;
use hq_core::config::ShareModel;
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

/// Shows what happens until `wanted`, or for `most`.
async fn until(
    from: &mut UnboundedReceiver<Push>,
    began: Instant,
    most: Duration,
    wanted: impl Fn(&Shown) -> bool,
) -> Option<Shown> {
    let end = tokio::time::Instant::now() + most;
    loop {
        let Push::Talk(shown) = tokio::time::timeout_at(end, from.recv()).await.ok()?? else {
            continue;
        };
        if !matches!(shown, Shown::Level { .. } | Shown::Partial { .. }) {
            println!(
                "{:7.2}  {}",
                began.elapsed().as_secs_f32(),
                serde_json::to_string(&shown).unwrap()
            );
        }
        if wanted(&shown) {
            return Some(shown);
        }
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
    let desktop = Desktop::open(DesktopInit {
        dir: home.clone(),
        bridge_key: dir.path().join("bridge.key"),
        config: HqConfig {
            ws_port: var("HQ_TALK_HQ_PORT").parse().unwrap(),
            web_auth_token: Some(var("HQ_TALK_HQ_TOKEN")),
            share_model: Some(ShareModel {
                to: var("HQ_TALK_MODELS"),
                model: None,
            }),
            ..HqConfig::default()
        },
        app_dir: None,
        home: None,
        path_var: None,
        login_shell: None,
    })
    .unwrap();
    let (tell, mut shown) = unbounded_channel();
    let talks = Arc::new(Talks::new(
        &home,
        Some(programs.clone()),
        Arc::new(move |push| drop(tell.send(push))),
    ));
    let status = talks.status(&desktop).await;
    println!("{}", serde_json::to_string(&status).unwrap());
    let began = Instant::now();
    talks.begin(&desktop).await.unwrap();
    let ready = |s: &Shown| matches!(s, Shown::Ready { .. });
    let minute = Duration::from_secs(60);
    until(&mut shown, began, minute, ready)
        .await
        .expect("never ready");

    let say = var("HQ_TALK_SAY");
    let say: Vec<&str> = say.split(',').collect();
    let mut working = 0;
    for (i, wav) in say.iter().enumerate() {
        let last = i + 1 == say.len();
        while last && working > 0 {
            let news = |s: &Shown| matches!(s, Shown::News { .. });
            until(&mut shown, began, minute, news)
                .await
                .expect("the work never came back");
            working -= 1;
            // It is told once nobody has spoken for a moment.
            until(&mut shown, began, minute, is_quiet).await;
        }
        println!("{:7.2}  -- {wav}", began.elapsed().as_secs_f32());
        play(
            &programs,
            std::fs::canonicalize(wav).unwrap().to_str().unwrap(),
        );
        if last {
            break;
        }
        loop {
            let next = until(&mut shown, began, minute, |s| {
                is_quiet(s) || matches!(s, Shown::Handed { .. })
            })
            .await
            .expect("no answer");
            if is_quiet(&next) {
                break;
            }
            working += 1;
        }
    }
    let over = |s: &Shown| matches!(s, Shown::Ended { .. });
    let ended = match until(&mut shown, began, Duration::from_secs(20), over).await {
        Some(ended) => ended,
        None => {
            assert!(talks.act(Act::End), "it was over and did not say so");
            until(&mut shown, began, minute, over)
                .await
                .expect("no end")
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
