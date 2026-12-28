//! Kasane のかな漢字変換エンジン。
#![forbid(unsafe_code)]

pub mod composition;
pub mod converter;
pub mod dictionary;
pub mod history;
pub mod kana;
mod lattice;
pub mod model;
mod numeral;
mod rewriter;
pub mod romaji;
pub mod session;
pub mod user_dictionary;
pub mod worker;
