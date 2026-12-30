use super::*;
use hq_core::config::Recipient;
use hq_llm::provider::{ChatResponse, ChunkStream};
use hq_talk::cards::Question;
use hq_talk::session::Came;
use std::sync::Mutex;

fn state() -> Arc<WsState> {
    crate::talk_api::tests::state().0
}

/// Writes its words in pieces and keeps what it was asked.
struct Provider(&'static [&'static str], Mutex<Vec<ChatRequest>>);

#[async_trait]
impl LlmProvider for Provider {
    fn name(&self) -> &str {
        "scripted"
    }

    async fn chat(&self, _: &ChatRequest) -> Result<ChatResponse> {
        bail!("a talk is streamed")
    }

    async fn chat_stream(&self, request: &ChatRequest) -> Result<ChunkStream> {
        self.1.lock().unwrap().push(request.clone());
        let mut parts = vec![Ok(StreamChunk::Reasoning("Let me think.".into()))];
        parts.extend(self.0.iter().map(|t| Ok(StreamChunk::Text(t.to_string()))));
        parts.push(Ok(StreamChunk::Done));
        Ok(futures::stream::iter(parts).boxed())
    }
}

/// A provider called `who` under the owner's folder rules.
pub(in crate::talk_api) fn cloud(
    state: &WsState,
    who: &str,
    rules: &[&str],
    says: &'static [&'static str],
) -> Cloud {
    let rules = EgressConfig {
        rules: rules.iter().map(|r| r.to_string()).collect(),
    };
    Cloud {
        model: Arc::new(CloudModel::new(
            Arc::new(Provider(says, Mutex::default())),
            None,
            "quick".into(),
        )),
        door: Door::new(state, rules, Audience::one(Recipient::new(who))),
    }
}

fn two_and_a_local_one() -> HqConfig {
    let entry = |name: &str, kind: &str, endpoint: &str, model: &str| json!({ "name": name, "kind": kind, "endpoint": endpoint, "model": model });
    HqConfig {
        backends: serde_json::from_value(json!({
            "primary": "big",
            "fallbacks": ["quick"],
            "backends": [
                entry("quick", "openrouter", "https://api.example.com/v1", "small-1"),
                entry("big", "kimi-code", "https://api.example.org/v1", "large-1"),
                entry("home", "openrouter", "http://127.0.0.1:11434/v1", "local-1"),
            ],
        }))
        .unwrap(),
        openrouter_api_key: Some("not-a-key".into()),
        kimi_code_api_key: Some("not-a-key".into()),
        ..HqConfig::default()
    }
}

#[tokio::test]
async fn it_hears_only_the_words_and_its_thinking_is_not_said() {
    let provider = Arc::new(Provider(&["It is ", "sunny."], Mutex::default()));
    let model = CloudModel::new(provider.clone(), None, "quick".into());
    let ask = vec![
        Message::new(Role::System, "You are HQ."),
        Message::new(Role::User, "What is it like outside"),
    ];
    let words: Vec<String> = model
        .write(ask)
        .await
        .unwrap()
        .map(|w| w.unwrap())
        .collect()
        .await;
    assert_eq!(words, ["It is ", "sunny."]);
    let asked = provider.1.lock().unwrap();
    assert_eq!(asked[0].model, "quick");
    assert!(asked[0].tools.is_empty(), "it can only write");
    assert_eq!(asked[0].messages.len(), 2);
}

#[test]
fn it_is_off_until_the_owner_turns_it_on() {
    assert!(!HqConfig::default().talk.cloud);
    let chat_may_change = config_edit::KEYS.iter().any(|k| k.path.starts_with("talk"));
    assert!(!chat_may_change, "this is the owner's own tap");
}

#[test]
fn the_choice_is_among_the_chats_own_models_and_never_a_local_one() {
    let mut config = two_and_a_local_one();
    let ids: Vec<String> = choices(&config).into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["big", "quick"], "the one the chat asks first leads");
    assert_eq!(choose(&config).unwrap().id, "big");
    config.talk.cloud_model = "quick".into();
    let picked = choose(&config).unwrap();
    assert_eq!(
        (picked.id.as_str(), picked.model.as_str()),
        ("quick", "small-1")
    );
    config.talk.cloud_model = "gone".into();
    assert_eq!(choose(&config).unwrap().id, "big");
    let told = settings(&config);
    assert_eq!(told["cloud"], json!(false));
    assert_eq!(told["models"].as_array().unwrap().len(), 2);

    config.local_only = true;
    assert!(choices(&config).is_empty(), "nothing leaves then");
    assert_eq!(settings(&config)["model"], Value::Null);
}

#[test]
fn a_talk_thinks_little_whatever_the_chat_is_set_to() {
    let mut config = two_and_a_local_one();
    for entry in &mut config.backends.backends {
        entry.effort = Some("high".into());
        assert_eq!(for_talk(entry).effort.as_deref(), Some("low"));
        entry.effort = Some("none".into());
        assert_eq!(for_talk(entry).effort.as_deref(), Some("none"));
        assert_eq!(for_talk(entry).model, entry.model);
    }
}

/// Counts how often its connection was opened.
#[derive(Default)]
struct Doorbell(std::sync::atomic::AtomicUsize);

#[async_trait]
impl LlmProvider for Doorbell {
    fn name(&self) -> &str {
        "doorbell"
    }
    async fn warm(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    async fn chat(&self, _: &ChatRequest) -> Result<ChatResponse> {
        bail!("not asked here")
    }
    async fn chat_stream(&self, _: &ChatRequest) -> Result<ChunkStream> {
        Ok(futures::stream::empty().boxed())
    }
}

#[tokio::test]
async fn a_quiet_connection_is_opened_again_while_the_owner_speaks() {
    let provider = Arc::new(Doorbell::default());
    let opened = || provider.0.load(std::sync::atomic::Ordering::Relaxed);
    let model = CloudModel::new(provider.clone(), None, "quick".into());
    model.soon().await;
    assert_eq!(opened(), 1, "nothing was open yet");
    let _ = model.write(Vec::new()).await.unwrap();
    model.soon().await;
    assert_eq!(opened(), 1, "it was just used");
    let long_ago = Instant::now().checked_sub(STILL_OPEN * 2);
    *model.used.lock().unwrap() = long_ago;
    model.soon().await;
    assert_eq!(opened(), 2);
}

#[tokio::test]
async fn it_does_not_think_first_only_when_the_model_says_it_can() {
    let plain = Arc::new(Provider(&["Slow."], Mutex::default()));
    let at_once = Arc::new(Provider(&["Quick."], Mutex::default()));
    let model = CloudModel::new(plain.clone(), Some(at_once.clone()), "learns-later".into());
    for can in [None, Some(false), Some(true)] {
        if let Some(can) = can {
            let mut known = ANSWERS_AT_ONCE.lock().unwrap();
            known.insert("learns-later".into(), can);
        }
        let _ = model.write(Vec::new()).await.unwrap();
    }
    assert_eq!(plain.1.lock().unwrap().len(), 2);
    assert_eq!(at_once.1.lock().unwrap().len(), 1);

    let supports = json!({ "reasoning_effort": ["none", "low", "high"], "vision": true });
    assert!(takes(supports.as_object().unwrap(), LEAST));
    let supports = json!({ "reasoning_effort": ["low"] });
    assert!(!takes(supports.as_object().unwrap(), LEAST));
    assert!(!takes(json!({}).as_object().unwrap(), LEAST));
}

#[test]
fn a_change_is_written_and_the_rest_of_the_file_stays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(&path, "# mine\ntheme: dark\n").unwrap();
    let change = |cloud, model: Option<&str>| Change {
        cloud,
        model: model.map(str::to_string),
    };
    write(&path, &change(Some(true), None)).unwrap();
    write(&path, &change(None, Some("quick: 1"))).unwrap();
    let config = HqConfig::load_from_path(&path).unwrap();
    assert!(config.talk.cloud);
    assert_eq!(config.talk.cloud_model, "quick: 1");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("# mine\ntheme: dark\n")
    );
    assert!(write(&path, &change(None, None)).is_err());
}

#[tokio::test]
async fn a_ruled_folder_and_a_private_note_never_reach_it() {
    let state = state();
    let note = |path: &str, text: &str| {
        let at = state.vault_path.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    note("Notebooks/Health/Knee.md", "The knee is better.");
    note("Notebooks/Garden.md", "The knee-high fence is painted.");
    note(
        "Notebooks/Own.md",
        "---\naudience: private\n---\nThe knee again.",
    );
    let hits = json!({ "hits": [
        { "kind": "note", "path": "Notebooks/Health/Knee.md", "text": "The knee is better." },
        { "kind": "note", "path": "Notebooks/Garden.md", "text": "The fence" },
        { "kind": "note", "path": "Notebooks/Own.md", "text": "The knee again." },
        { "kind": "task", "title": "Buy a knee pad" },
    ]});
    let rules = ["Notebooks/Health = home-model"];
    let door = cloud(&state, "vendor", &rules, &[]).door;
    let left = door.hits(hits.clone()).unwrap();
    let (told, _) = super::super::tell_hits(&state, &left, "knee", true);
    assert!(
        told.contains("fence is painted") && told.contains("Buy a knee pad"),
        "{told}"
    );
    assert!(
        !told.contains("better") && !told.contains("again"),
        "{told}"
    );
    // The owner's own computer is told all of it.
    let (told, _) = super::super::tell_hits(&state, &hits, "knee", false);
    assert!(told.contains("better") && told.contains("again"), "{told}");
}

#[tokio::test]
async fn what_hq_wrote_is_told_only_where_no_rule_shuts_the_provider_out() {
    let state = state();
    let news = || {
        vec![News {
            job: "1".into(),
            came: Came::Done,
            words: "Look at my results".into(),
            text: "The knee is better.".into(),
        }]
    };
    let card = || {
        vec![Card {
            id: "c".into(),
            title: "HQ has a question".into(),
            about: "The knee".into(),
            question: Some(Question {
                text: "Which knee?".into(),
                options: vec![],
            }),
            declines: true,
            new: true,
        }]
    };
    let rules = ["Notebooks/Health = home-model, trusted"];
    let shut = cloud(&state, "vendor", &rules, &[]).door;
    assert_eq!(shut.news(news())[0].text, "The answer is in the chat.");
    let held = shut.cards(card());
    assert!(held[0].question.is_none() && held[0].about.is_empty());

    for open in [
        cloud(&state, "trusted", &rules, &[]).door,
        cloud(&state, "vendor", &[], &[]).door,
    ] {
        assert_eq!(open.news(news())[0].text, "The knee is better.");
        assert!(open.cards(card())[0].question.is_some());
    }
}

#[tokio::test]
async fn a_model_hq_does_not_have_is_refused() {
    let change = Change {
        cloud: Some(true),
        model: Some("no-such-model-anywhere".into()),
    };
    let answer = change_settings_handler(State(state()), Json(change)).await;
    assert!(answer.is_err());
}
