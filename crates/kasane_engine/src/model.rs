//! かな漢字変換の言語モデルとの接続。
//!
//! モデルの実装を [`LanguageModel`] の背後に置く。変換器はモデルの種類に依存せず、
//! テストは推論を行わない実装を使う。
//!
//! ```
//! use std::error::Error;
//!
//! use kasane_engine::model::{LanguageModel, Review, ReviewRequest};
//!
//! /// 「京」で始まる表記だけを受け入れるモデル。
//! struct Capital;
//!
//! impl LanguageModel for Capital {
//!     fn review(
//!         &mut self,
//!         request: ReviewRequest<'_>,
//!     ) -> Result<Review, Box<dyn Error + Send + Sync>> {
//!         Ok(if request.candidate.starts_with('京') {
//!             Review::Accepted
//!         } else {
//!             Review::Revise {
//!                 prefix: "京".to_owned(),
//!                 is_complete: false,
//!             }
//!         })
//!     }
//! }
//! ```

use std::{error::Error, ops::Range};

/// モデルに検証を依頼する候補。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReviewRequest<'a> {
    /// ひらがなの読み。
    pub reading: &'a str,
    /// 挿入位置の前にある、確定済みの文字列。
    pub left_context: &'a str,
    /// 検証する表記。
    pub candidate: &'a str,
    /// `candidate` の中で、ユーザーが登録または選択した単語の範囲(バイト)。両端は、文字の
    /// 境界にある。モデルの実装は、ほかの位置で panic してよい。
    pub preferred: &'a [Range<usize>],
}

/// 候補の検証の結果。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Review {
    /// モデルの判断が候補と一致した。
    Accepted,
    /// モデルの判断が途中から異なる。
    Revise {
        /// 候補と一致した部分に、モデルの提案を続けた文字列。
        prefix: String,
        /// モデルが `prefix` で表記の終わりと判断したかどうか。
        is_complete: bool,
    },
}

/// かな漢字変換の言語モデル。
///
/// 実装の例は、[モジュールの説明](self)にある。
pub trait LanguageModel {
    /// 候補を検証する。
    ///
    /// # Errors
    ///
    /// 推論に失敗した場合にエラーを返す。
    fn review(
        &mut self,
        request: ReviewRequest<'_>,
    ) -> Result<Review, Box<dyn Error + Send + Sync>>;
}
