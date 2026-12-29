//! GitHub as the signed-in owner: the connection kept in the Lockbox and the `github` tool. It sits
//! low so that the Lockbox's own rules can ask about it; connecting and the repository work are in
//! `github`.

pub mod account;
pub mod api_tool;
pub(crate) mod http;
