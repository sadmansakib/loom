//! Live provider API checks, one module per provider. Every test is
//! `#[ignore]`d; each module's docs give its key and run command.

// Integration tests sit outside Clippy.toml's allow-*-in-tests reach
// (rust-clippy#13981); unwrap/expect/panic are correct test behavior.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// Live diagnostics: these tests are run with `--nocapture` precisely so
// their observations are printed for manual verification.
#![allow(clippy::print_stdout)]

mod common;
mod deepseek;
mod groq;
mod live_key;
mod openrouter;
