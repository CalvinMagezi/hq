//! Tree-sitter for HQ: the syntax check an edit must pass before it is pushed, and the symbol
//! outline that lets a coder read one declaration instead of a whole file.
//!
//! Dart, TypeScript and TSX, JavaScript, Rust, Python, Kotlin, JSON, YAML and TOML. A path is
//! matched to its language by extension; anything else is not checked and has no outline. The
//! grammars are C compiled by the `cc` crate, which cross-compiles for Android with the NDK's
//! clang like the rest of the workspace's C dependencies.

mod check;
mod lang;
mod outline;

pub use check::{Diagnostic, DiagnosticKind, FileDiagnostics, check, check_files, render};
pub use lang::Lang;
pub use outline::{Outline, OutlineError, Symbol, outline};

#[cfg(test)]
mod tests;
