//! The part of `hq-tools` every tool depends on: the `HqTool` trait and `ToolRegistry`
//! (`registry`), shared helpers (`util`).
//!
//! It depends only on `hq-core`. That is what lets other crates, and the tool crates split out of
//! `hq-tools`, depend on the trait without pulling in the 100,000 lines of tools themselves.
//! Name these modules as `hq_tool_api::...` everywhere, `hq-tools` included; `hq-tools` keeps
//! only the root `HqTool`, `ToolRegistry` and `ToolSummary` names.

pub mod aliases;
pub mod arg_check;
pub mod ask_words;
pub mod connected;
pub mod files;
pub mod next_step;
pub mod office;
pub mod office_qa;
pub mod pictures;
pub mod registry;
pub mod seen_mail;
pub mod skip_permissions;
pub mod tool_rank;
pub mod traits;
pub mod util;
