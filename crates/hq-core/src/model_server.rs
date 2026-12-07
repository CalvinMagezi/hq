//! A local model server (Ollama) and the context HQ needs from it.
//!
//! Ollama's OpenAI-style `/v1` route cannot set a model's context size: a request that names
//! `num_ctx` is answered without an error and the field is dropped, so a model that loaded with
//! Ollama's default (as little as 4096 tokens) silently cuts the start of a prompt that does not
//! fit, and HQ's own prompt is 8 to 12 thousand tokens before the first word is said. The one way
//! to set it is a model made with `PARAMETER num_ctx`. HQ makes that copy itself
//! (`hq-ctx<N>-<model>`, through `/api/create`, which shares the weights and never touches the
//! owner's own tag) in two places: `hq_llm::ollama` for the Ollama on this computer, and here for
//! a computer that lends its model to a hub, so the hub's chats are not cut short either.

use std::time::Duration;

/// Prefix of the models HQ makes so Ollama runs a model with the context HQ needs.
pub const ALIAS_PREFIX: &str = "hq-ctx";
/// The context HQ asks for at most: 32,768 tokens holds HQ's prompt and a long answer, and is
/// safe for a 14B model on 24 GB.
pub const WANTED_CONTEXT: u32 = 32_768;
/// How long one call to the model server may take. A copy is made from metadata and is quick.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// The name of the context copy of `model`: `qwen3:8b` at 32768 is `hq-ctx32768-qwen3:8b`. A path
/// in the name (`hf.co/user/model`) becomes `-`, since a copy has no namespace and a model name a
/// hub accepts has no `_`.
pub fn alias_name(model: &str, num_ctx: u32) -> String {
    let lower = model.trim().to_lowercase();
    let (name, tag) = match lower.rsplit_once(':') {
        Some((n, t)) if !t.contains('/') => (n.to_string(), t.to_string()),
        _ => (lower.clone(), "latest".to_string()),
    };
    format!("{ALIAS_PREFIX}{num_ctx}-{}:{tag}", name.replace('/', "-"))
}

/// The context a copy made by [`alias_name`] was given, read back from its name.
pub fn alias_context(name: &str) -> Option<u32> {
    let rest = name.rsplit('/').next().unwrap_or(name);
    let digits = rest.strip_prefix(ALIAS_PREFIX)?;
    let (n, _) = digits.split_once('-')?;
    n.parse().ok()
}

/// A copy's name without its prefix, for showing to a person: `hq-ctx32768-qwen3:8b` is
/// `qwen3:8b`. Any other name is returned as it is.
pub fn plain_name(name: &str) -> String {
    match (alias_context(name), name.strip_prefix(ALIAS_PREFIX)) {
        (Some(_), Some(rest)) => rest.split_once('-').map_or(name, |(_, m)| m).to_string(),
        _ => name.to_string(),
    }
}

/// What to lend for a model: the name hubs should use, and the context it will have, when HQ
/// knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lendable {
    pub name: String,
    pub context: Option<u64>,
}

/// The model to lend in place of `model`: HQ's context copy of it, made on the server at `base`
/// (`http://127.0.0.1:11434`) if it is not there yet. When the copy cannot be made (an Ollama
/// too old to take `from` and `parameters`, or a server that is not Ollama) the model itself is
/// lent, as before, with no context claimed.
pub async fn lendable(client: &reqwest::Client, base: &str, model: &str) -> Lendable {
    if let Some(n) = alias_context(model) {
        return Lendable {
            name: model.to_string(),
            context: Some(u64::from(n)),
        };
    }
    let plain = Lendable {
        name: model.to_string(),
        context: None,
    };
    let num_ctx = wanted_context(client, base, model).await;
    let alias = alias_name(model, num_ctx);
    // A name a hub would refuse (it takes letters, digits and `._:/-@+`) would take the whole
    // offer down with it, so such a model is lent as it is.
    if !alias
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._:/-@+".contains(c))
    {
        return plain;
    }
    if exists(client, base, &alias).await {
        return Lendable {
            name: alias,
            context: Some(u64::from(num_ctx)),
        };
    }
    let made = client
        .post(format!("{base}/api/create"))
        .timeout(CALL_TIMEOUT)
        .json(&serde_json::json!({
            "model": alias,
            "from": model,
            "parameters": { "num_ctx": num_ctx },
            "stream": false,
        }))
        .send()
        .await;
    match made {
        Ok(resp) if resp.status().is_success() => Lendable {
            name: alias,
            context: Some(u64::from(num_ctx)),
        },
        Ok(resp) => {
            tracing::warn!(
                model,
                "model server: could not make a {num_ctx}-token copy (answered {}); lending the model as it is, so its own context applies",
                resp.status().as_u16()
            );
            plain
        }
        Err(e) => {
            tracing::warn!(
                model,
                "model server: could not make a {num_ctx}-token copy ({e}); lending the model as it is"
            );
            plain
        }
    }
}

/// The context to ask for: [`WANTED_CONTEXT`], or the model's own limit when that is smaller.
async fn wanted_context(client: &reqwest::Client, base: &str, model: &str) -> u32 {
    let shown: Option<serde_json::Value> = async {
        client
            .post(format!("{base}/api/show"))
            .timeout(CALL_TIMEOUT)
            .json(&serde_json::json!({ "model": model }))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()
    }
    .await;
    let limit = shown
        .as_ref()
        .and_then(|s| s["model_info"].as_object())
        .and_then(|info| {
            info.iter()
                .find(|(k, _)| k.ends_with(".context_length"))
                .and_then(|(_, v)| v.as_u64())
        });
    match limit {
        Some(n) if n > 0 => u32::try_from(n).unwrap_or(u32::MAX).min(WANTED_CONTEXT),
        _ => WANTED_CONTEXT,
    }
}

async fn exists(client: &reqwest::Client, base: &str, model: &str) -> bool {
    client
        .post(format!("{base}/api/show"))
        .timeout(CALL_TIMEOUT)
        .json(&serde_json::json!({ "model": model }))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn a_copy_is_named_for_its_context_and_read_back() {
        assert_eq!(alias_name("qwen3:8b", 32768), "hq-ctx32768-qwen3:8b");
        assert_eq!(alias_name("Llama3.2", 8192), "hq-ctx8192-llama3.2:latest");
        let pathy = alias_name("hf.co/user/model:Q4", 32768);
        assert_eq!(pathy, "hq-ctx32768-hf.co-user-model:q4");
        assert!(!pathy.contains('_'), "a hub refuses `_` in a model name");
        assert_eq!(alias_context("hq-ctx32768-qwen3:8b"), Some(32768));
        assert_eq!(alias_context("ollama/hq-ctx8192-x:latest"), Some(8192));
        assert_eq!(alias_context("qwen3:8b"), None);
        assert_eq!(alias_context("hq-ctxabc-x"), None);
        assert_eq!(plain_name("hq-ctx32768-qwen3:8b"), "qwen3:8b");
        assert_eq!(plain_name("qwen3:8b"), "qwen3:8b");
    }

    async fn server_with_limit(limit: u64) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/show"))
            .and(body_partial_json(serde_json::json!({"model": "qwen3:8b"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "model_info": { "qwen3.context_length": limit }
            })))
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn a_missing_copy_is_made_once_and_lent_with_its_context() {
        let server = server_with_limit(40_960).await;
        // The copy is not there yet.
        Mock::given(method("POST"))
            .and(path("/api/show"))
            .and(body_partial_json(
                serde_json::json!({"model": "hq-ctx32768-qwen3:8b"}),
            ))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/create"))
            .and(body_partial_json(serde_json::json!({
                "model": "hq-ctx32768-qwen3:8b", "from": "qwen3:8b",
                "parameters": { "num_ctx": 32768 }
            })))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "success"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = reqwest::Client::new();
        let lent = lendable(&client, &server.uri(), "qwen3:8b").await;
        assert_eq!(
            lent,
            Lendable {
                name: "hq-ctx32768-qwen3:8b".into(),
                context: Some(32768)
            }
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn an_existing_copy_is_reused_and_a_small_model_gets_its_own_limit() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/show"))
            .and(body_partial_json(serde_json::json!({"model": "tiny:1b"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "model_info": { "tiny.context_length": 8192 }
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/show"))
            .and(body_partial_json(
                serde_json::json!({"model": "hq-ctx8192-tiny:1b"}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
            .mount(&server)
            .await;
        // Making it again would fail the test.
        Mock::given(method("POST"))
            .and(path("/api/create"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        let lent = lendable(&reqwest::Client::new(), &server.uri(), "tiny:1b").await;
        assert_eq!(lent.name, "hq-ctx8192-tiny:1b");
        assert_eq!(lent.context, Some(8192));
        server.verify().await;
    }

    #[tokio::test]
    async fn a_server_that_cannot_make_the_copy_lends_the_model_as_it_is() {
        let server = server_with_limit(40_960).await;
        Mock::given(method("POST"))
            .and(path("/api/show"))
            .and(body_partial_json(
                serde_json::json!({"model": "hq-ctx32768-qwen3:8b"}),
            ))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/create"))
            .respond_with(ResponseTemplate::new(400).set_body_string("unknown field"))
            .mount(&server)
            .await;
        let lent = lendable(&reqwest::Client::new(), &server.uri(), "qwen3:8b").await;
        assert_eq!(
            lent,
            Lendable {
                name: "qwen3:8b".into(),
                context: None
            }
        );
        // A name that is already a copy is left alone.
        let again = lendable(
            &reqwest::Client::new(),
            &server.uri(),
            "hq-ctx32768-qwen3:8b",
        )
        .await;
        assert_eq!(again.context, Some(32768));
    }
}
