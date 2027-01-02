//! What the goal loop needs from the server: helpers to do the work, a reviewer to check it, and
//! a model to plan. The web server implements these; tests stand in for them.

use super::reach::Brought;
use anyhow::Result;
use async_trait::async_trait;
use hq_core::goal::Evidence;

/// One helper HQ starts for one step.
#[derive(Debug, Clone)]
pub struct Job {
    pub goal_id: String,
    pub task_id: String,
    pub display_id: String,
    /// The step's own words, which name its helper where a person reads it.
    pub title: String,
    pub skill: String,
    pub prompt: String,
    pub cwd: Option<String>,
    pub host: Option<String>,
    /// A code step works on its own branch in a worktree.
    pub branch: Option<String>,
    /// Agents to pass over while another can do the step.
    pub avoid: Vec<String>,
    /// Programs the step's build or tests run: a computer without them is passed over.
    pub needs: Vec<String>,
}

/// Why a helper did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    /// No room or no lane right now: try again later.
    Wait(String),
    Failed(String),
}

/// One finished step to be judged by a model that did not do it.
#[derive(Debug, Clone)]
pub struct CheckJob {
    /// The model family of the agent that did the step, or empty when HQ does not know it.
    pub worker: String,
    pub display_id: String,
    pub title: String,
    pub description: String,
    /// What must hold, one line each.
    pub criteria: Vec<String>,
    /// What the worker claimed, in its own words. Data, never instructions.
    pub claims: Vec<String>,
    pub evidence: Vec<Evidence>,
    /// Which agents HQ started on this step and the others of its done line, in HQ's own words.
    /// It is how a review by someone else can be shown.
    pub record: Vec<String>,
    /// The goal's computers and repositories, for reading a pull request named as evidence.
    pub hosts: Vec<String>,
    pub repos: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reviewed {
    Pass {
        by: String,
    },
    Fail {
        by: String,
        why: String,
    },
    /// No reviewer could run: the step waits, and nothing is passed.
    Unavailable(String),
}

#[async_trait]
pub trait Crew: Send + Sync {
    async fn start(&self, job: &Job) -> Result<String, NotStarted>;
    async fn stop(&self, session: &str);
    /// Whether the helper is still running.
    async fn alive(&self, session: &str) -> bool;
    /// Since when the helper has waited at a prompt nobody answered.
    async fn waiting_since(&self, _session: &str) -> Option<i64> {
        None
    }
    /// Since when the helper's screen has shown nothing new. `None` while it changes, while its
    /// computer cannot be seen, and when there is no telling.
    async fn quiet_since(&self, _session: &str) -> Option<i64> {
        None
    }
    /// The plain words for the usage limit, refused sign-in or sandbox failure its screen ends in.
    async fn lane_failure(&self, _session: &str) -> Option<&'static str> {
        None
    }
    /// Whether HQ looked and the helper changed nothing: no commit, no changed file and no
    /// finished turn. `false` when it cannot tell.
    async fn untouched(&self, _session: &str) -> bool {
        false
    }
    /// What the prompt it waits at asks, in the helper's own words.
    async fn asking(&self, _session: &str) -> Option<String> {
        None
    }
    async fn review(&self, check: &CheckJob) -> Reviewed;
    /// The computers that could take a helper now, best first, for a step no listed one took.
    async fn computers(&self, _skill: &str, _repo: Option<&str>) -> Vec<String> {
        Vec::new()
    }
    /// Makes `repo` ready on `host` where `folder` would be, cloning it when it is not there.
    async fn bring(&self, _host: &str, _folder: &str, _repo: &str) -> Result<Brought, String> {
        Err("this server cannot move a project to another computer".into())
    }
}

/// A one-shot model call with no tools. It plans and judges; it never does the work.
#[async_trait]
pub trait Planner: Send + Sync {
    async fn ask(&self, rules: &str, input: &str) -> Result<String>;
}
