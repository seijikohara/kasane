//! かな漢字変換の言語モデルとの接続。
//!
//! モデルの実装を [`LanguageModel`] の背後に置く。変換器はモデルの種類に依存せず、
//! テストは推論を行わない実装を使う。

use std::{error::Error, ops::Range};

/// モデルに検証を依頼する候補。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewRequest<'a> {
    /// ひらがなの読み。
    pub reading: &'a str,
    /// 挿入位置の前にある、確定済みの文字列。
    pub left_context: &'a str,
    /// 検証する表記。
    pub candidate: &'a str,
    /// `candidate` の中で、ユーザーが登録または選択した単語の範囲(バイト)。
    pub preferred: &'a [Range<usize>],
}

/// 候補の検証の結果。
#[derive(Clone, Debug, PartialEq, Eq)]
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
