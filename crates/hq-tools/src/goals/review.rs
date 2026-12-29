//! Judging one finished step with a model that did not do it, under the same rules as task
//! verification. Anything short of a cited pass on every criterion is not a pass.

use serde_json::Value;

use super::crew::{CheckJob, Planner, Reviewed};
use crate::tasks::verify::reviewer::{
    Judgement, ReviewRequest, ReviewTask, SYSTEM_PROMPT, build_prompt, parse_answer,
};

pub async fn by_model(
    model: &dyn Planner,
    name: &str,
    job: &CheckJob,
    observations: Value,
) -> Reviewed {
    let criteria = if job.criteria.is_empty() {
        vec![job.title.clone()]
    } else {
        job.criteria.clone()
    };
    let request = ReviewRequest {
        task: ReviewTask {
            display_id: job.display_id.clone(),
            title: job.title.clone(),
            description: job.description.clone(),
            tier: 0,
        },
        criteria: criteria.clone(),
        observations,
        flags: Vec::new(),
        model: name.to_string(),
    };
    let reply = match model.ask(SYSTEM_PROMPT, &build_prompt(&request)).await {
        Ok(r) => r,
        Err(e) => return Reviewed::Unavailable(format!("{e:#}")),
    };
    let answer = match parse_answer(&reply, &criteria) {
        Ok(a) => a,
        Err(e) => return Reviewed::Unavailable(e),
    };
    let short = answer
        .criteria
        .iter()
        .find(|c| c.result != Judgement::Pass || c.observation_ids.is_empty());
    match short {
        None => Reviewed::Pass {
            by: name.to_string(),
        },
        Some(c) => Reviewed::Fail {
            by: name.to_string(),
            why: if c.note.is_empty() {
                format!("not shown: {}", c.text)
            } else {
                c.note.clone()
            },
        },
    }
}
