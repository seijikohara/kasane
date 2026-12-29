//! かな漢字変換の言語モデル「zenz」による候補の検証。
//!
//! [`Zenz`] は、辞書で作った候補をモデルに渡し、各位置でモデルの予測と一致するかを
//! 調べる。一致しない場合は、一致した部分とモデルの予測を、変換器への制約として返す。
//! 候補の全体を 1 回の推論で調べるため、1 文字ずつ生成する方式より推論の回数が少ない。
//!
//! ```no_run
//! use std::path::Path;
//!
//! use kasane_engine::model::{LanguageModel as _, Review, ReviewRequest};
//! use kasane_neural::Zenz;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
//! let mut model = Zenz::load(Path::new("assets/zenz.gguf"))?;
//! let review = model.review(ReviewRequest {
//!     reading: "きしゃがきしゃした",
//!     left_context: "",
//!     candidate: "記者が帰社した",
//!     preferred: &[],
//! })?;
//! if let Review::Revise { prefix, .. } = review {
//!     println!("モデルの提案: {prefix}");
//! }
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]

mod prompt;

use std::{
    error::Error,
    ffi::c_char,
    num::NonZeroU32,
    ops::Range,
    path::Path,
    pin::pin,
    sync::{Mutex, OnceLock, PoisonError},
};

use kasane_engine::model::{LanguageModel, Review, ReviewRequest};
use llama_cpp_2::{
    LogOptions,
    context::{LlamaContext, params::LlamaContextParams},
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::{
        LlamaModel,
        params::{LlamaModelParams, kv_overrides::ParamOverrideValue},
    },
    send_logs_to_tracing,
    token::LlamaToken,
};
use thiserror::Error;

/// 1 回の推論で扱うトークンの数の上限。左文脈、読み、候補の合計が収まる大きさである。
const CONTEXT_LENGTH: u32 = 512;
/// 推論に使う CPU スレッドの数。計算の大部分を GPU が行うため、少ない数で足りる。
const THREADS: i32 = 2;
/// GPU で計算する層の数。モデルの層の数より大きい値は、すべての層を表す。
const GPU_LAYERS: u32 = 99;
/// モデルが実際に使う、文の終わりのトークン。ファイルのメタデータとは異なる。
const END_OF_SENTENCE: LlamaToken = LlamaToken(3);
/// 1 文字を構成するトークンの数の上限。UTF-8 の 1 文字は最大 4 バイトである。
const MAX_TOKENS_PER_CHARACTER: usize = 4;
/// ユーザーが登録または選択した単語を、モデルの予測より優先する度合い(対数オッズ)。
const PREFERENCE_MARGIN: f32 = 4.;

/// モデルを使えない理由。
#[derive(Debug, Error)]
pub enum ZenzError {
    /// 推論の環境を初期化できない。
    #[error("推論の環境を初期化できない: {0}")]
    Backend(String),
    /// モデルのファイルを読み込めない。
    #[error("モデルを読み込めない: {0}")]
    Model(String),
    /// 推論に失敗した。
    #[error("推論に失敗した: {0}")]
    Inference(String),
    /// 入力が長すぎる。
    #[error("入力が長すぎる: {0} トークン")]
    LongInput(usize),
}

type Context<'a> = LlamaContext<'a>;

self_cell::self_cell!(
    /// モデルと、モデルを参照する推論の状態。
    struct Loaded {
        owner: LlamaModel,
        #[not_covariant]
        dependent: Context,
    }
);

/// zenz のモデル。
pub struct Zenz {
    loaded: Loaded,
    /// 推論の状態に残っているトークン。共通の先頭部分の計算を省くために使う。
    cached: Vec<LlamaToken>,
}

impl std::fmt::Debug for Zenz {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Zenz")
            .field("cached", &self.cached.len())
            .finish_non_exhaustive()
    }
}

/// llama.cpp の初期化は、プロセスで 1 回だけ行える。
fn backend() -> Result<&'static LlamaBackend, ZenzError> {
    static BACKEND: OnceLock<LlamaBackend> = OnceLock::new();
    static INITIALIZATION: Mutex<()> = Mutex::new(());

    let _guard = INITIALIZATION
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(backend) = BACKEND.get() {
        return Ok(backend);
    }
    // 初期化の前に設定しないと、Metal のログが標準エラー出力に出る。
    send_logs_to_tracing(LogOptions::default().with_logs_enabled(false));
    let backend = LlamaBackend::init().map_err(|error| ZenzError::Backend(error.to_string()))?;
    Ok(BACKEND.get_or_init(|| backend))
}

impl Zenz {
    /// GGUF 形式のファイルからモデルを読み込む。
    ///
    /// # Errors
    ///
    /// ファイルを読み込めない場合と、GPU を使えない場合にエラーを返す。
    pub fn load(path: &Path) -> Result<Self, ZenzError> {
        // llama-cpp-2 は、デバッグビルドでファイルがない時に異常終了する。
        std::fs::metadata(path).map_err(|error| ZenzError::Model(error.to_string()))?;
        let backend = backend()?;
        let mut parameters = pin!(
            LlamaModelParams::default()
                .with_use_mmap(true)
                .with_n_gpu_layers(GPU_LAYERS)
        );
        // llama.cpp は、ファイルに書かれた前処理の名前を知らない。同じ処理である
        // GPT-2 の名前に置き換える。
        parameters.as_mut().append_kv_override(
            c"tokenizer.ggml.pre",
            ParamOverrideValue::Str(override_text(b"gpt-2")),
        );
        let model = LlamaModel::load_from_file(backend, path, &parameters)
            .map_err(|error| ZenzError::Model(error.to_string()))?;
        let loaded = Loaded::try_new(model, |model| {
            let parameters = LlamaContextParams::default()
                .with_n_ctx(NonZeroU32::new(CONTEXT_LENGTH))
                .with_n_batch(CONTEXT_LENGTH)
                .with_n_ubatch(CONTEXT_LENGTH)
                .with_n_threads(THREADS)
                .with_n_threads_batch(THREADS)
                .with_offload_kqv(true)
                .with_no_perf(true);
            model
                .new_context(backend, parameters)
                .map_err(|error| ZenzError::Model(error.to_string()))
        })?;
        Ok(Self {
            loaded,
            cached: Vec::new(),
        })
    }

    fn tokenize(&self, text: &str) -> Vec<LlamaToken> {
        self.loaded
            .borrow_owner()
            .vocab()
            .tokenize(text.as_bytes(), false, false)
    }

    fn token_bytes(&self, token: LlamaToken) -> Vec<u8> {
        self.loaded
            .borrow_owner()
            .vocab()
            .token_to_piece(token, false, None)
    }

    /// `tokens` を推論し、`from` 以降の各位置で `read` を呼び出す。
    ///
    /// `read` は、位置と、次のトークンのスコアの一覧を受け取る。
    fn infer(
        &mut self,
        tokens: &[LlamaToken],
        from: usize,
        mut read: impl FnMut(usize, &[f32]),
    ) -> Result<(), ZenzError> {
        if tokens.len() > CONTEXT_LENGTH as usize {
            return Err(ZenzError::LongInput(tokens.len()));
        }
        let common = self
            .cached
            .iter()
            .zip(tokens)
            .take_while(|(cached, token)| cached == token)
            .count()
            .min(from);
        // 途中で失敗した場合に、誤った状態を再利用しないようにする。
        self.cached.clear();
        self.loaded
            .with_dependent_mut(|_, context| -> Result<(), Box<dyn Error + Send + Sync>> {
                context.kv_cache_seq_rm(0, Some(u32::try_from(common)?), None)?;
                let mut batch = LlamaBatch::new(tokens.len() - common, 1);
                for (position, &token) in tokens.iter().enumerate().skip(common) {
                    batch.add(token, i32::try_from(position)?, &[0], position >= from)?;
                }
                context.decode(&mut batch)?;
                for position in from..tokens.len() {
                    read(
                        position,
                        context.get_logits_ith(i32::try_from(position - common)?),
                    );
                }
                Ok(())
            })
            .map_err(|error| ZenzError::Inference(error.to_string()))?;
        self.cached.extend_from_slice(tokens);
        Ok(())
    }

    /// `tokens` の次のトークンを予測する。
    fn predict(&mut self, tokens: &[LlamaToken]) -> Result<LlamaToken, ZenzError> {
        let mut next = END_OF_SENTENCE;
        self.infer(tokens, tokens.len().saturating_sub(1), |_, scores| {
            next = best(scores).0;
        })?;
        Ok(next)
    }

    /// 候補を検証する。
    fn check(&mut self, request: ReviewRequest<'_>) -> Result<Review, ZenzError> {
        let mut tokens = self.tokenize(&prompt::build(request.reading, request.left_context));
        let start = tokens.len();
        let candidate = prompt::normalize(request.candidate);
        tokens.extend(self.tokenize(&candidate));

        let expected =
            |position: usize| tokens.get(position + 1).copied().unwrap_or(END_OF_SENTENCE);
        let ranges = self.token_ranges(&tokens[start..]);
        let preferred: Vec<Range<usize>> = request
            .preferred
            .iter()
            .map(|range| prompt::normalized_range(request.candidate, range))
            .collect();
        let mut mismatch = None;
        self.infer(&tokens, start - 1, |position, scores| {
            if mismatch.is_some() {
                return;
            }
            let (predicted, score) = best(scores);
            let expected = expected(position);
            let is_accepted = predicted == expected
                || ranges
                    .get(position + 1 - start)
                    .and_then(|range| preference(range, &preferred))
                    .is_some_and(|preference| match preference {
                        Preference::Inside => true,
                        Preference::Start => score_of(scores, expected) + PREFERENCE_MARGIN > score,
                    });
            if !is_accepted {
                mismatch = Some((position + 1, predicted));
            }
        })?;
        let Some((end, predicted)) = mismatch else {
            return Ok(Review::Accepted);
        };

        tokens.truncate(end);
        let mut prefix: Vec<u8> = tokens[start..]
            .iter()
            .flat_map(|&token| self.token_bytes(token))
            .collect();
        let mut next = predicted;
        for _ in 0..MAX_TOKENS_PER_CHARACTER {
            if next == END_OF_SENTENCE {
                break;
            }
            prefix.extend(self.token_bytes(next));
            if std::str::from_utf8(&prefix).is_ok() {
                break;
            }
            // トークンが文字の途中で終わる。残りのバイトも予測する。
            tokens.push(next);
            next = self.predict(&tokens)?;
        }
        let prefix = String::from_utf8(prefix)
            .map_err(|_| ZenzError::Inference("文字が完結しない".to_owned()))?;
        Ok(Review::Revise {
            prefix: prompt::restore(&prefix, request.candidate),
            is_complete: next == END_OF_SENTENCE,
        })
    }

    /// 各トークンに対応する、候補の中の範囲(バイト)を返す。
    fn token_ranges(&self, tokens: &[LlamaToken]) -> Vec<Range<usize>> {
        let mut end = 0;
        tokens
            .iter()
            .map(|&token| {
                let start = end;
                end += self.token_bytes(token).len();
                start..end
            })
            .collect()
    }
}

impl LanguageModel for Zenz {
    fn review(
        &mut self,
        request: ReviewRequest<'_>,
    ) -> Result<Review, Box<dyn Error + Send + Sync>> {
        Ok(self.check(request)?)
    }
}

/// 優先する単語の中でのトークンの位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preference {
    /// 単語の先頭
    Start,
    /// 単語の途中
    Inside,
}

fn preference(token: &Range<usize>, preferred: &[Range<usize>]) -> Option<Preference> {
    preferred
        .iter()
        .find(|word| word.contains(&token.start))
        .map(|word| {
            if word.start == token.start {
                Preference::Start
            } else {
                Preference::Inside
            }
        })
}

/// スコアが最大のトークンと、そのスコアを返す。
fn best(scores: &[f32]) -> (LlamaToken, f32) {
    (0..)
        .map(LlamaToken)
        .zip(scores.iter().copied())
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .unwrap_or((END_OF_SENTENCE, f32::NEG_INFINITY))
}

fn score_of(scores: &[f32], token: LlamaToken) -> f32 {
    usize::try_from(token.0)
        .ok()
        .and_then(|index| scores.get(index).copied())
        .unwrap_or(f32::NEG_INFINITY)
}

/// 上書きする文字列を、llama.cpp が使う固定長の形にする。
fn override_text(text: &[u8]) -> [c_char; 128] {
    let mut value = [0; 128];
    for (target, &byte) in value.iter_mut().zip(text) {
        *target = byte.cast_signed();
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_tokens_in_preferred_words() {
        let preferred = [3..9, 15..18];
        assert_eq!(preference(&(0..3), &preferred), None);
        assert_eq!(preference(&(3..6), &preferred), Some(Preference::Start));
        assert_eq!(preference(&(6..9), &preferred), Some(Preference::Inside));
        assert_eq!(preference(&(9..12), &preferred), None);
    }

    #[test]
    fn finds_the_token_with_the_highest_score() {
        assert_eq!(best(&[0., 2., 1.]), (LlamaToken(1), 2.));
        assert!(score_of(&[0.], LlamaToken(5)).is_infinite());
    }
}
