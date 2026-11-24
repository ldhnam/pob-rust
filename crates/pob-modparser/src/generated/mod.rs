//! Code generated from Path of Building's mod parser by `cargo run -p pob-export -- codegen`.
//! Don't edit the files in this folder by hand: change the generator and run it again.
//!
//! - `tables`: the pattern tables (pattern → value as JSON).
//! - `functions`: the table entries that are Lua functions, transpiled to Rust.
//! - `config_apply`: the config options' `apply` functions (from `ConfigOptions.lua`).

pub mod config_apply;
pub mod functions;
pub mod tables;
