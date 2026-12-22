//! Adapter tests against a mock HTTP server, one module per provider.
//!
//! One test binary, so the modules share [`common`] and link once.

// Integration tests sit outside Clippy.toml's allow-*-in-tests reach
// (rust-clippy#13981); unwrap/expect/panic are correct test behavior.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod anthropic;
mod common;
mod custom;
mod deepseek;
mod glm;
mod groq;
mod nvidia;
mod openrouter;
