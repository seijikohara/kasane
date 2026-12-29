//! Kasane のかな漢字変換エンジン。
//!
//! macOS の API に依存しない。入力メソッドは、[`session::Session`] にキー入力を渡し、表示する
//! 内容を受け取る。[`converter::Converter`] は、辞書、ユーザー辞書、学習履歴を使い、読みを
//! 変換する。
//!
//! 辞書を作り、読みを変換する例を示す。
//!
//! ```
//! use kasane_engine::{
//!     converter::{Converter, Request},
//!     dictionary::{Dictionary, PosId, builder::DictionaryBuilder},
//! };
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! // 文頭と文末のほかに、名詞だけを持つ辞書を作る。
//! let noun = PosId::new(1);
//! let mut builder = DictionaryBuilder::new(2);
//! builder.add_word("きょう", noun, noun, 100, "今日")?;
//! builder.add_word("は", noun, noun, 10, "は")?;
//!
//! let converter = Converter::new(Dictionary::new(builder.build()?)?);
//! let conversion = converter.convert(Request {
//!     reading: "きょうは",
//!     ..Request::default()
//! });
//! assert_eq!(conversion.surface(), "今日は");
//! # Ok(())
//! # }
//! ```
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
