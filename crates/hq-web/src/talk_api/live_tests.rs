use super::*;
use futures::stream::BoxStream;
use hq_db::talks;
use hq_talk::front;
use hq_talk::loan;

/// Answers every question with the same words, and a summary with none.
struct Says(&'static str);

#[async_trait]
impl FrontModel for Says {
    async fn write(
        &self,
        messages: Vec<front::Message>,
    ) -> Result<BoxStream<'static, Result<String>>> {
        let sum = messages.last().unwrap().content.starts_with("The talk:");
        let words = if sum { "NONE" } else { self.0 };
        Ok(futures::stream::iter([Ok(words.to_string())]).boxed())
    }
}

/// A computer behind `<name>-talk.sock` that lends, or says why not.
fn computer(dir: &Path, name: &str, model: Result<&'static str, No>) {
    let socket = dir.join(format!("{name}{TALK_SOCKET_SUFFIX}"));
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let model = model.map(|says| {
                let model: Arc<dyn FrontModel> = Arc::new(Says(says));
                ("small".to_string(), model)
            });
            tokio::spawn(loan::lend(stream, model));
        }
    });
}

fn state() -> Arc<WsState> {
    let vault = std::env::temp_dir().join(format!("hq-live-{}", uuid::Uuid::new_v4()));
    let mut state = WsState::new(vault, None);
    state.hq_config = Some(Arc::new(HqConfig::default()));
    Arc::new(state)
}

struct Phone {
    say: Option<UnboundedSender<String>>,
    told: UnboundedReceiver<Value>,
}

impl Phone {
    fn call(state: &Arc<WsState>, bridge: &Path) -> Self {
        Self::call_with(state, bridge, None)
    }

    fn call_with(state: &Arc<WsState>, bridge: &Path, cloud: Option<Cloud>) -> Self {
        let (say, said) = unbounded_channel();
        let (tell, told) = unbounded_channel();
        tokio::spawn(serve(
            state.clone(),
            bridge.to_path_buf(),
            cloud,
            said,
            tell,
        ));
        Self {
            say: Some(say),
            told,
        }
    }

    fn send(&self, line: Value) {
        self.say.as_ref().unwrap().send(line.to_string()).unwrap();
    }

    async fn next(&mut self) -> Option<Value> {
        tokio::time::timeout(Duration::from_secs(20), self.told.recv())
            .await
            .expect("nothing more came")
    }

    async fn until(&mut self, key: &str, value: &str) -> Value {
        loop {
            let line = self.next().await.expect("the talk is over");
            if line[key] == value {
                return line;
            }
        }
    }
}

#[tokio::test]
async fn the_phone_hears_and_speaks_and_hq_does_the_rest() {
    let (state, dir) = (state(), tempfile::tempdir().unwrap());
    computer(dir.path(), "away", Err(No::NoModel));
    computer(dir.path(), "desk", Ok("It is sunny today."));
    let mut phone = Phone::call(&state, dir.path());
    let id = phone.next().await.unwrap()["on"]
        .as_str()
        .unwrap()
        .to_string();
    phone.send(json!({"event":"ready","microphone":"m","speaker":"s","earbuds":false}));
    phone.send(json!({"event":"heard","turn":1,"text":"What is the weather like"}));
    let say = phone.until("do", "say").await;
    assert_eq!(
        (&say["reply"], &say["text"]),
        (&json!(1), &json!("It is sunny today."))
    );
    assert_eq!(say["aloud"], json!("It is sunny today."));
    phone.until("do", "said").await;
    phone.send(json!({"event":"sounding","reply":1}));
    phone.send(json!({"event":"spoken","reply":1}));
    phone.until("show", "line").await;
    phone.send(json!({"not":"a line of a talk"}));
    phone.send(json!({"act":"end"}));
    let ended = phone.until("show", "ended").await;
    assert_eq!(ended["how"], json!({"how":"saved"}));
    assert!(phone.next().await.is_none(), "and then it hangs up");
    let lines = state.db.with_conn(|c| talks::lines(c, &id)).unwrap();
    let said: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(said, ["What is the weather like", "It is sunny today."]);
}

#[tokio::test]
async fn a_phone_that_goes_away_leaves_its_talk_saved() {
    let (state, dir) = (state(), tempfile::tempdir().unwrap());
    computer(dir.path(), "desk", Ok("Good."));
    let mut phone = Phone::call(&state, dir.path());
    let id = phone.next().await.unwrap()["on"]
        .as_str()
        .unwrap()
        .to_string();
    phone.send(json!({"event":"ready","microphone":"m","speaker":"s","earbuds":false}));
    phone.send(json!({"event":"heard","turn":1,"text":"Remember this"}));
    phone.until("do", "said").await;
    phone.send(json!({"event":"sounding","reply":1}));
    phone.until("show", "line").await;
    phone.say = None;
    phone.until("show", "ended").await;
    let talk = state.db.with_conn(|c| talks::get(c, &id)).unwrap().unwrap();
    assert!(talk.ended_at.is_some() && talk.message_id.is_some());
}

#[tokio::test]
async fn without_a_lent_model_there_is_no_talk_and_the_reason_is_told() {
    let state = state();
    let none = tempfile::tempdir().unwrap();
    let mut phone = Phone::call(&state, none.path());
    assert_eq!(phone.next().await.unwrap(), json!({"no":"no_lender"}));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(format!("gone{TALK_SOCKET_SUFFIX}")), "").unwrap();
    computer(dir.path(), "desk", Err(No::Busy));
    let mut phone = Phone::call(&state, dir.path());
    assert_eq!(phone.next().await.unwrap(), json!({"no":"busy"}));
    assert!(phone.next().await.is_none());
    let open = state.db.with_conn(talks::open).unwrap();
    assert!(open.is_empty(), "nothing was begun");
}

#[tokio::test]
async fn a_providers_model_answers_only_when_no_computer_does_and_the_phone_is_told() {
    let state = state();
    let cloud = || super::super::cloud::tests::cloud(&state, "vendor", &[], &["From afar."]);
    let dir = tempfile::tempdir().unwrap();
    computer(dir.path(), "desk", Ok("From the desk."));
    let mut phone = Phone::call_with(&state, dir.path(), Some(cloud()));
    let on = phone.next().await.unwrap();
    assert!(on["on"].is_string() && on.get("cloud").is_none(), "{on}");
    phone.send(json!({"act":"end"}));
    while phone.next().await.is_some() {}

    let busy = tempfile::tempdir().unwrap();
    computer(busy.path(), "desk", Err(No::Busy));
    let mut phone = Phone::call_with(&state, busy.path(), Some(cloud()));
    assert_eq!(phone.next().await.unwrap()["cloud"], json!("vendor"));
    phone.send(json!({"event":"ready","microphone":"m","speaker":"s","earbuds":false}));
    phone.send(json!({"event":"heard","turn":1,"text":"Where are you"}));
    assert_eq!(phone.until("do", "say").await["text"], json!("From afar."));
}
