//! The models the signed-in account can use.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{DEFAULT_MODEL, Failure, Plan};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanModel {
    pub id: String,
    pub name: String,
}

/// The account's models, in OpenAI's own order.
pub async fn list_models(plan: &Plan) -> Result<Vec<PlanModel>, Failure> {
    let token = super::access_token(plan, None).await?;
    let response = crate::http::SHARED_HTTP_CLIENT
        .get(format!("{}/models", plan.endpoints.api))
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| Failure::Unreachable(e.without_url().to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(Failure::Refused(format!("status {status}")));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|e| Failure::Unreachable(e.without_url().to_string()))?;
    Ok(parse_models(&body))
}

pub(super) fn parse_models(body: &Value) -> Vec<PlanModel> {
    body["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let id = m["slug"].as_str().filter(|s| !s.trim().is_empty())?;
            Some(PlanModel {
                id: id.to_string(),
                name: m["display_name"].as_str().unwrap_or(id).to_string(),
            })
        })
        .collect()
}

/// GPT-6 Luna when the account lists it, else another Luna, else the first model listed. With no
/// list at all the default is kept, and the first turn says if the account lacks it.
pub fn choose_model(models: &[PlanModel]) -> String {
    models
        .iter()
        .find(|m| m.id == DEFAULT_MODEL)
        .or_else(|| models.iter().find(|m| m.id.contains("luna")))
        .or_else(|| models.first())
        .map_or_else(|| DEFAULT_MODEL.to_string(), |m| m.id.clone())
}
