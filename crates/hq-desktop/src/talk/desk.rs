//! HQ's own side of a talk, reached over `/api/talk` with the sign-in the rest of the app uses.
//! It can save lines, look things up, hand over a line of the owner's and hear how that goes. It can
//! answer a question of HQ's or turn a request down, and has no way to say yes to one: HQ holds the
//! rules (`talk_api/cards.rs`).

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_talk::cards::Card;
use hq_talk::front::Summary;
use hq_talk::plan::Plan;
use hq_talk::session::{Came, Desk, Job, Line, News, Stopped};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;

const ANSWER_WITHIN: Duration = Duration::from_secs(20);
/// HQ holds a question for news this long, and the wait here is a little longer.
const NEWS_WAIT: Duration = Duration::from_secs(20);

pub struct HubDesk {
    client: reqwest::Client,
    base: String,
    token: String,
    /// What was told last, so HQ knows it arrived.
    told: Mutex<Vec<(String, Came)>>,
    /// The mark of what waited when it was last asked.
    mark: Mutex<String>,
}

#[derive(Deserialize)]
struct Started {
    id: String,
    known: String,
}

/// Why a talk could not begin with HQ.
#[derive(Debug, thiserror::Error)]
pub enum NoDesk {
    #[error("HQ did not answer")]
    NoHq,
    #[error("HQ refused the sign-in")]
    SignIn,
    /// It runs a version from before talks.
    #[error("that HQ cannot talk yet")]
    TooOld,
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?)
}

impl HubDesk {
    /// Begins a talk with the HQ at `upstream`, which `token` belongs to, and gives what the front
    /// voice should know.
    pub async fn begin(upstream: SocketAddr, token: String) -> Result<(Self, String), NoDesk> {
        let client = client().map_err(|_| NoDesk::NoHq)?;
        let base = format!("http://{upstream}/api/talk");
        let answer = client
            .post(&base)
            .bearer_auth(&token)
            .json(&json!({}))
            .timeout(ANSWER_WITHIN)
            .send()
            .await
            .map_err(|_| NoDesk::NoHq)?;
        match answer.status().as_u16() {
            200 => {}
            401 => return Err(NoDesk::SignIn),
            403..=405 => return Err(NoDesk::TooOld),
            _ => return Err(NoDesk::NoHq),
        }
        let bytes = answer.bytes().await.map_err(|_| NoDesk::NoHq)?;
        // An older HQ answers a route it does not know with its web page.
        let started: Started = serde_json::from_slice(&bytes).map_err(|_| NoDesk::TooOld)?;
        if !started.id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(NoDesk::NoHq);
        }
        let desk = Self {
            client,
            base: format!("{base}/{}", started.id),
            token,
            told: Mutex::default(),
            mark: Mutex::default(),
        };
        Ok((desk, started.known))
    }

    async fn post(&self, what: &str, body: &Value, within: Duration) -> Result<Vec<u8>> {
        let answer = self
            .client
            .post(format!("{}/{what}", self.base))
            // HQ wants it on whatever answers for the owner.
            .header("x-hq-client", "desktop")
            .bearer_auth(&self.token)
            .json(body)
            .timeout(within)
            .send()
            .await
            .context("HQ did not answer")?;
        if !answer.status().is_success() {
            bail!("HQ answered {} to {what}", answer.status());
        }
        Ok(answer.bytes().await.context("the answer broke off")?.into())
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        what: &str,
        body: Value,
        within: Duration,
    ) -> Result<T> {
        let answer = self.post(what, &body, within).await?;
        serde_json::from_slice(&answer).context("not the answer that was expected")
    }

    /// Has HQ forget the words of the talk. The card stays in the chat.
    pub async fn forget(&self) -> Result<()> {
        let answer = self
            .client
            .delete(&self.base)
            .bearer_auth(&self.token)
            .timeout(ANSWER_WITHIN)
            .send()
            .await
            .context("HQ did not answer")?;
        if !answer.status().is_success() {
            bail!("HQ answered {}", answer.status());
        }
        Ok(())
    }
}

#[async_trait]
impl Desk for HubDesk {
    async fn keep(&self, lines: Vec<Line>) -> Result<()> {
        self.post("lines", &json!({ "lines": lines }), ANSWER_WITHIN)
            .await
            .map(|_| ())
    }

    async fn look(&self, words: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Found {
            found: String,
        }
        let found: Found = self
            .ask("look", json!({ "words": words }), ANSWER_WITHIN)
            .await?;
        Ok(found.found)
    }

    async fn stop(&self, job: &str) -> Result<Stopped> {
        #[derive(Deserialize)]
        struct How {
            stopped: Stopped,
        }
        let how: How = self
            .ask("stop", json!({ "job": job }), ANSWER_WITHIN)
            .await?;
        Ok(how.stopped)
    }

    async fn change(&self, job: &str, line: u64) -> Result<Job> {
        self.ask("change", json!({ "job": job, "line": line }), ANSWER_WITHIN)
            .await
    }

    async fn hand(&self, line: u64) -> Result<Job> {
        self.ask("hand", json!({ "line": line }), ANSWER_WITHIN)
            .await
    }

    async fn news(&self) -> Result<Vec<News>> {
        #[derive(Deserialize)]
        struct Told {
            news: Vec<News>,
        }
        loop {
            let told: Vec<Value> = self
                .told
                .lock()
                .unwrap()
                .iter()
                .map(|(job, came)| json!({ "job": job, "came": came }))
                .collect();
            let body = json!({ "told": told, "wait_secs": NEWS_WAIT.as_secs() });
            let got: Told = self.ask("news", body, NEWS_WAIT + ANSWER_WITHIN).await?;
            *self.told.lock().unwrap() = got.news.iter().map(|n| (n.job.clone(), n.came)).collect();
            if !got.news.is_empty() {
                return Ok(got.news);
            }
        }
    }

    async fn waiting(&self) -> Result<Vec<Card>> {
        #[derive(Deserialize)]
        struct Waiting {
            cards: Vec<Card>,
            mark: String,
        }
        loop {
            let mark = self.mark.lock().unwrap().clone();
            let body = json!({ "mark": mark, "wait_secs": NEWS_WAIT.as_secs() });
            let answer = self.post("cards", &body, NEWS_WAIT + ANSWER_WITHIN).await?;
            // An older HQ answers a route it does not know with its web page. It cannot tell, so
            // the talk goes on without.
            let Ok(got) = serde_json::from_slice::<Waiting>(&answer) else {
                return std::future::pending().await;
            };
            if got.mark != mark {
                *self.mark.lock().unwrap() = got.mark;
                return Ok(got.cards);
            }
        }
    }

    async fn answer(&self, card: &str, line: u64) -> Result<()> {
        let body = json!({ "card": card, "line": line });
        self.post("answer", &body, ANSWER_WITHIN).await.map(|_| ())
    }

    async fn pick(&self, card: &str, option: &str) -> Result<()> {
        let body = json!({ "card": card, "option": option });
        self.post("pick", &body, ANSWER_WITHIN).await.map(|_| ())
    }

    async fn decline(&self, card: &str) -> Result<()> {
        let body = json!({ "card": card });
        self.post("decline", &body, ANSWER_WITHIN).await.map(|_| ())
    }

    async fn note(&self, plan: &Plan) -> Result<()> {
        self.post("plan", &json!({ "plan": plan }), ANSWER_WITHIN)
            .await
            .map(|_| ())
    }

    async fn earlier(&self, words: &str) -> Result<Option<Plan>> {
        #[derive(Deserialize)]
        struct Found {
            plan: Option<Plan>,
        }
        let found: Found = self
            .ask("earlier", json!({ "words": words }), ANSWER_WITHIN)
            .await?;
        Ok(found.plan)
    }

    async fn close(&self, summary: Summary) -> Result<()> {
        self.post("end", &json!(summary), ANSWER_WITHIN)
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, StatusCode, Uri};
    use std::sync::Arc;

    type Asked = Arc<Mutex<Vec<(String, Value)>>>;

    async fn hq(asked: Asked) -> SocketAddr {
        let answer = move |uri: Uri, headers: HeaderMap, body: axum::body::Bytes| {
            let asked = asked.clone();
            async move {
                if headers.get("authorization").is_none_or(|t| t != "Bearer t") {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                let path = uri.path().trim_start_matches("/api/talk").to_string();
                if !path.is_empty() && !headers.contains_key("x-hq-client") {
                    return Err(StatusCode::FORBIDDEN);
                }
                let body = serde_json::from_slice(&body).unwrap_or_default();
                let first = {
                    let mut asked = asked.lock().unwrap();
                    asked.push((path.clone(), body));
                    asked.iter().filter(|(p, _)| *p == path).count() == 1
                };
                Ok(axum::Json(match path.as_str() {
                    "" => json!({ "id": "a1", "known": "It is Monday." }),
                    "/a1/look" => json!({ "found": "It rains." }),
                    "/a1/hand" => json!({ "id": "3", "words": "fix it" }),
                    "/a1/news" if first => json!({ "news": [
                        { "job": "3", "came": "done", "words": "fix it", "text": "Fixed." }
                    ]}),
                    "/a1/news" => json!({ "news": [
                        { "job": "4", "came": "needs_tap", "words": "send it" }
                    ]}),
                    "/a1/cards" if first => json!({ "mark": "m1", "cards": [
                        { "id": "val_1", "title": "Delete a note", "declines": true }
                    ]}),
                    "/a1/cards" => json!({ "mark": "m2", "cards": [] }),
                    _ => json!({}),
                }))
            }
        };
        let app = axum::Router::new().fallback(answer);
        let at = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = at.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(at, app).await });
        address
    }

    #[tokio::test]
    async fn it_asks_hq_and_tells_what_arrived() {
        let asked = Asked::default();
        let at = hq(asked.clone()).await;
        let (desk, known) = HubDesk::begin(at, "t".into()).await.unwrap();
        assert_eq!(known, "It is Monday.");
        assert_eq!(desk.look("rain").await.unwrap(), "It rains.");
        assert_eq!(desk.hand(3).await.unwrap().words, "fix it");
        assert_eq!(desk.news().await.unwrap()[0].text, "Fixed.");
        assert_eq!(desk.news().await.unwrap()[0].came, Came::NeedsTap);
        desk.close(Summary::default()).await.unwrap();
        let asked = asked.lock().unwrap();
        let news: Vec<&Value> = asked
            .iter()
            .filter(|(p, _)| p == "/a1/news")
            .map(|(_, body)| &body["told"])
            .collect();
        assert_eq!(*news[0], json!([]));
        assert_eq!(*news[1], json!([{ "job": "3", "came": "done" }]));
        assert_eq!(asked.last().unwrap().0, "/a1/end");
    }

    #[tokio::test]
    async fn what_waits_is_told_when_it_changes_and_settled_by_its_id() {
        let asked = Asked::default();
        let at = hq(asked.clone()).await;
        let (desk, _) = HubDesk::begin(at, "t".into()).await.unwrap();
        assert_eq!(desk.waiting().await.unwrap()[0].id, "val_1");
        assert!(desk.waiting().await.unwrap().is_empty());
        desk.answer("val_2", 4).await.unwrap();
        desk.pick("val_2", "b").await.unwrap();
        desk.decline("val_1").await.unwrap();
        let asked = asked.lock().unwrap();
        let sent: Vec<_> = asked[2..]
            .iter()
            .map(|(p, b)| (p.as_str(), b.clone()))
            .collect();
        assert_eq!(
            sent,
            [
                ("/a1/cards", json!({ "mark": "m1", "wait_secs": 20 })),
                ("/a1/answer", json!({ "card": "val_2", "line": 4 })),
                ("/a1/pick", json!({ "card": "val_2", "option": "b" })),
                ("/a1/decline", json!({ "card": "val_1" })),
            ]
        );
    }

    #[tokio::test]
    async fn a_refused_sign_in_and_no_hq_are_told_apart() {
        let at = hq(Asked::default()).await;
        assert!(matches!(
            HubDesk::begin(at, "wrong".into()).await,
            Err(NoDesk::SignIn)
        ));
        let gone = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nobody = gone.local_addr().unwrap();
        drop(gone);
        assert!(matches!(
            HubDesk::begin(nobody, "t".into()).await,
            Err(NoDesk::NoHq)
        ));
    }
}
