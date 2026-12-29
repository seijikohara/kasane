//! 言語モデルを使う変換を、専用のスレッドで行う。
//!
//! キー入力を処理するスレッドは、短い時間だけ結果を待つ。時間内に終わらない変換の結果は、
//! [`Completion`] として後から届く。新しい依頼が来ると、古い変換を中断する。
//!
//! ```
//! use std::{
//!     sync::{Arc, mpsc::channel},
//!     time::Duration,
//! };
//!
//! use kasane_engine::{
//!     converter::{Converter, Effort},
//!     session::{Key, KeyEvent, Session, Settings},
//!     worker::{Limits, Worker},
//! };
//! # use std::error::Error;
//! # use kasane_engine::{
//! #     dictionary::{Dictionary, PosId, builder::DictionaryBuilder},
//! #     model::{LanguageModel, Review, ReviewRequest},
//! # };
//! # /// 「感」で始まる表記を選ぶモデル。
//! # struct Feeling;
//! # impl LanguageModel for Feeling {
//! #     fn review(&mut self, request: ReviewRequest<'_>) -> Result<Review, Box<dyn Error + Send + Sync>> {
//! #         Ok(if request.candidate.starts_with('感') {
//! #             Review::Accepted
//! #         } else {
//! #             Review::Revise { prefix: "感".to_owned(), is_complete: false }
//! #         })
//! #     }
//! # }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let noun = PosId::new(1);
//! # let mut builder = DictionaryBuilder::new(2);
//! # for (reading, cost, surface) in [("かんじ", 100, "漢字"), ("かんじ", 200, "感じ")] {
//! #     builder.add_word(reading, noun, noun, cost, surface)?;
//! # }
//! # let dictionary = Dictionary::new(builder.build()?)?;
//! let converter = Arc::new(Converter::new(dictionary));
//! let limits = Limits {
//!     live_wait: Duration::from_millis(10),
//!     explicit_wait: Duration::from_millis(100),
//!     idle_time: Duration::from_secs(180),
//!     effort: Effort { max_reviews: 3 },
//! };
//! let (sender, completions) = channel();
//! let worker = Worker::spawn(
//!     converter.clone(),
//!     limits,
//!     Box::new(|| Ok(Box::new(Feeling))),
//!     move |completion| drop(sender.send(completion)),
//! )?;
//!
//! let mut session = Session::new(converter, worker.backend(), Settings::default());
//! for key in "kanji".chars() {
//!     session.handle(KeyEvent::new(Key::Character(key)));
//! }
//! // 辞書だけで変換した「漢字」を、後から届くモデルの結果が置き換える。
//! while session.view().text() != "感じ" {
//!     let completion = completions.recv_timeout(Duration::from_secs(10))?;
//!     session.complete(completion.revision, completion.conversion);
//! }
//! # Ok(())
//! # }
//! ```

use std::{
    error::Error,
    fmt,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use crate::{
    converter::{Conversion, Converter, Effort, Request},
    model::LanguageModel,
    session::{Backend, Job, Purpose, Revision},
};

/// 言語モデルを読み込む処理。
pub type LoadModel =
    Box<dyn FnMut() -> Result<Box<dyn LanguageModel>, Box<dyn Error + Send + Sync>> + Send>;

/// [`ModelBackend`] を区別する番号。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BackendId(u64);

/// 時間内に終わらなかった変換の結果。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Completion {
    /// 変換を依頼した [`ModelBackend`] の番号。
    pub backend: BackendId,
    /// 依頼の番号。
    pub revision: Revision,
    /// 変換結果。
    pub conversion: Conversion,
}

/// 変換を待つ時間と、モデルの使い方。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Limits {
    /// 入力の途中の変換を待つ時間。
    pub live_wait: Duration,
    /// ユーザーが指示した変換を待つ時間。
    pub explicit_wait: Duration,
    /// 使わないモデルを解放するまでの時間。
    pub idle_time: Duration,
    /// 1 回の変換でのモデルの呼び出し方。
    pub effort: Effort,
}

/// 変換を行うスレッドとの接続。
///
/// 値を破棄すると、[`Worker::shut_down`] と同じ処理を行う。
#[derive(Debug)]
pub struct Worker {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
    next_backend: AtomicU64,
}

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// 最新の依頼の番号。古い変換の中断に使う。
    latest: AtomicU64,
    limits: Limits,
}

#[derive(Debug, Default)]
struct State {
    pending: Option<Ticket>,
    /// 依頼したスレッドが結果を待っている依頼の番号。
    awaited: Option<u64>,
    finished: Option<(u64, Conversion)>,
    is_enabled: bool,
    /// モデルを読み込み済みかどうか。
    is_ready: bool,
    is_closed: bool,
}

#[derive(Debug)]
struct Ticket {
    number: u64,
    backend: BackendId,
    job: Job,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        self.lock().is_closed = true;
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_all();
    }
}

impl Worker {
    /// スレッドを始める。モデルは、最初の依頼の時に読み込む。
    ///
    /// `on_complete` は、変換を行うスレッドで呼び出される。
    ///
    /// # Errors
    ///
    /// OS がスレッドを作成できない場合にエラーを返す。
    pub fn spawn(
        converter: Arc<Converter>,
        limits: Limits,
        load: LoadModel,
        on_complete: impl Fn(Completion) + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                is_enabled: true,
                ..State::default()
            }),
            changed: Condvar::new(),
            latest: AtomicU64::new(0),
            limits,
        });
        let thread_shared = shared.clone();
        let thread = thread::Builder::new()
            .name("kasane-model".to_owned())
            .spawn(move || {
                // モデルは、スレッドの間を移動できない場合がある。
                Thread {
                    shared: thread_shared,
                    converter,
                    load,
                    on_complete,
                    model: None,
                }
                .run();
            })?;
        Ok(Self {
            shared,
            thread: Mutex::new(Some(thread)),
            next_backend: AtomicU64::new(0),
        })
    }

    /// 1 つの入力欄のための接続を作る。
    #[must_use]
    pub fn backend(&self) -> ModelBackend {
        ModelBackend {
            id: BackendId(self.next_backend.fetch_add(1, Ordering::Relaxed)),
            shared: self.shared.clone(),
        }
    }

    /// 言語モデルを使うかどうかを変える。使わない場合は、モデルを解放する。
    pub fn set_enabled(&self, is_enabled: bool) {
        let mut state = self.shared.lock();
        if state.is_enabled == is_enabled {
            return;
        }
        state.is_enabled = is_enabled;
        state.pending = None;
        // ロックを外した後に番号を進めると、間に届いた新しい依頼を中断する。
        self.shared.latest.fetch_add(1, Ordering::Relaxed);
        drop(state);
        self.shared.changed.notify_all();
    }

    /// モデルを読み込み済みかどうかを返す。
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.shared.lock().is_ready
    }

    /// 実行中の変換を中断し、モデルを解放する。解放が終わるまで待つ。
    ///
    /// GPU を使うモデルは、プロセスの終了の前に解放する必要がある。変換を行うスレッドで
    /// 呼び出した場合は、待たずに戻る。モデルは、呼び出し元の処理が終わった後に解放する。
    pub fn shut_down(&self) {
        self.shared.close();
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // 自身の終了を待つと、`join` が panic する。
        if let Some(thread) = thread
            && thread.thread().id() != thread::current().id()
        {
            // スレッドの panic は、既定のフックが記録している。
            drop(thread.join());
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shut_down();
    }
}

/// 1 つの入力欄のための、言語モデルとの接続。
#[derive(Debug)]
pub struct ModelBackend {
    id: BackendId,
    shared: Arc<Shared>,
}

impl ModelBackend {
    /// [`Completion::backend`] と一致する番号を返す。
    #[must_use]
    pub const fn id(&self) -> BackendId {
        self.id
    }
}

impl Backend for ModelBackend {
    #[expect(
        clippy::significant_drop_tightening,
        reason = "結果を待つ間のロックは `Condvar` が外す。lint は、`Condvar` に渡したロックを区別しない"
    )]
    fn convert(&mut self, job: Job, purpose: Purpose) -> Option<Conversion> {
        let limits = self.shared.limits;
        let mut state = self.shared.lock();
        if !state.is_enabled || state.is_closed {
            return None;
        }
        let number = self.shared.latest.fetch_add(1, Ordering::Relaxed) + 1;
        state.pending = Some(Ticket {
            number,
            backend: self.id,
            job,
        });
        state.finished = None;
        self.shared.changed.notify_all();
        // モデルの読み込みには時間がかかるため、読み込みが終わるまでは待たない。
        if !state.is_ready {
            return None;
        }
        state.awaited = Some(number);
        let wait = match purpose {
            Purpose::LiveConversion => limits.live_wait,
            Purpose::ExplicitConversion => limits.explicit_wait,
        };
        let (mut state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, wait, |state| state.finished.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        state.awaited = None;
        state.finished.take().map(|(_, conversion)| conversion)
    }
}

/// 変換を行うスレッドの状態。
struct Thread<F> {
    shared: Arc<Shared>,
    converter: Arc<Converter>,
    load: LoadModel,
    on_complete: F,
    model: Option<Box<dyn LanguageModel>>,
}

impl<F> fmt::Debug for Thread<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Thread").finish_non_exhaustive()
    }
}

impl<F: Fn(Completion)> Thread<F> {
    fn run(mut self) {
        while let Some(ticket) = self.next_ticket() {
            if self.model.is_none() && !self.load_model() {
                continue;
            }
            let Some(model) = self.model.as_deref_mut() else {
                continue;
            };
            let latest = &self.shared.latest;
            let is_cancelled = || latest.load(Ordering::Relaxed) != ticket.number;
            let conversion = self.converter.convert_with_model(
                Request {
                    reading: &ticket.job.reading,
                    left_context: &ticket.job.left_context,
                },
                model,
                self.shared.limits.effort,
                &is_cancelled,
            );
            if is_cancelled() {
                continue;
            }
            let mut state = self.shared.lock();
            if state.awaited == Some(ticket.number) {
                state.finished = Some((ticket.number, conversion));
                self.shared.changed.notify_all();
            } else {
                drop(state);
                (self.on_complete)(Completion {
                    backend: ticket.backend,
                    revision: ticket.job.revision,
                    conversion,
                });
            }
        }
    }

    /// 次の依頼を待つ。接続が閉じた場合は `None` を返す。
    fn next_ticket(&mut self) -> Option<Ticket> {
        let shared = self.shared.clone();
        let mut state = shared.lock();
        loop {
            if state.is_closed {
                return None;
            }
            if !state.is_enabled && self.model.is_some() {
                state = self.unload_model(&shared, state);
                continue;
            }
            if let Some(ticket) = state.pending.take() {
                return Some(ticket);
            }
            if self.model.is_none() {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            let (next, timeout) = shared
                .changed
                .wait_timeout(state, shared.limits.idle_time)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
            if timeout.timed_out() && state.pending.is_none() {
                state = self.unload_model(&shared, state);
            }
        }
    }

    /// モデルを解放する。解放には時間がかかるため、その間は状態のロックを外す。
    fn unload_model<'a>(
        &mut self,
        shared: &'a Shared,
        mut state: MutexGuard<'a, State>,
    ) -> MutexGuard<'a, State> {
        state.is_ready = false;
        drop(state);
        self.model = None;
        shared.lock()
    }

    /// モデルを読み込む。失敗した場合は、以後の依頼で待たないように無効にする。
    fn load_model(&mut self) -> bool {
        match (self.load)() {
            Ok(model) => {
                self.model = Some(model);
                self.shared.lock().is_ready = true;
                true
            }
            Err(error) => {
                log::error!("言語モデルを読み込めない: {error}");
                self.shared.lock().is_enabled = false;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;
    use crate::{
        dictionary::{Dictionary, PosId, builder::DictionaryBuilder},
        model::{Review, ReviewRequest},
    };

    /// 結果が届くまで待つ時間の上限。
    const TIMEOUT: Duration = Duration::from_secs(10);

    /// 指定した表記を提案するモデル。
    struct Suggests(&'static str);

    impl LanguageModel for Suggests {
        fn review(
            &mut self,
            request: ReviewRequest<'_>,
        ) -> Result<Review, Box<dyn Error + Send + Sync>> {
            if request.candidate == self.0 {
                return Ok(Review::Accepted);
            }
            Ok(Review::Revise {
                prefix: self.0.to_owned(),
                is_complete: true,
            })
        }
    }

    fn converter() -> Arc<Converter> {
        let mut builder = DictionaryBuilder::new(1);
        for (surface, cost) in [("今日", 0), ("京", 10), ("経", 20)] {
            builder
                .add_word("きょう", PosId::BOUNDARY, PosId::BOUNDARY, cost, surface)
                .unwrap();
        }
        Arc::new(Converter::new(
            Dictionary::new(builder.build().unwrap()).unwrap(),
        ))
    }

    fn worker(
        wait: Duration,
        idle_time: Duration,
        load: LoadModel,
    ) -> (Worker, Receiver<Completion>) {
        let limits = Limits {
            live_wait: wait,
            explicit_wait: wait,
            idle_time,
            effort: Effort { max_reviews: 3 },
        };
        let (sender, receiver) = channel();
        let worker = Worker::spawn(converter(), limits, load, move |completion| {
            // テストが先に終わった場合は、結果を使わない。
            drop(sender.send(completion));
        })
        .unwrap();
        (worker, receiver)
    }

    fn job(revision: u64) -> Job {
        Job {
            revision: Revision(revision),
            reading: "きょう".to_owned(),
            left_context: String::new(),
        }
    }

    #[test]
    fn returns_the_first_result_later_and_the_next_result_immediately() {
        let (worker, completions) =
            worker(TIMEOUT, TIMEOUT, Box::new(|| Ok(Box::new(Suggests("京")))));
        let mut backend = worker.backend();
        assert_eq!(backend.convert(job(1), Purpose::LiveConversion), None);
        let completion = completions.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(
            (completion.backend, completion.revision),
            (backend.id(), Revision(1))
        );
        assert_eq!(completion.conversion.surface(), "京");

        assert!(worker.is_ready());
        let conversion = backend.convert(job(2), Purpose::ExplicitConversion);
        assert_eq!(conversion.unwrap().surface(), "京");
        assert!(completions.try_recv().is_err());
    }

    #[test]
    fn does_not_wait_longer_than_the_limit() {
        let (worker, completions) = worker(
            Duration::ZERO,
            TIMEOUT,
            Box::new(|| Ok(Box::new(Suggests("経")))),
        );
        let mut backend = worker.backend();
        for revision in 1..=2 {
            assert_eq!(
                backend.convert(job(revision), Purpose::LiveConversion),
                None
            );
            let completion = completions.recv_timeout(TIMEOUT).unwrap();
            assert_eq!(completion.revision, Revision(revision));
        }
    }

    #[test]
    fn can_be_dropped_on_its_own_thread() {
        let slot = Arc::new(Mutex::new(None::<Worker>));
        let (sender, dropped) = channel();
        let limits = Limits {
            live_wait: TIMEOUT,
            explicit_wait: TIMEOUT,
            idle_time: TIMEOUT,
            effort: Effort { max_reviews: 3 },
        };
        let on_complete = {
            let slot = slot.clone();
            move |_| {
                drop(slot.lock().unwrap().take());
                sender.send(()).unwrap();
            }
        };
        let load: LoadModel = Box::new(|| Ok(Box::new(Suggests("京"))));
        let worker = Worker::spawn(converter(), limits, load, on_complete).unwrap();
        let mut backend = worker.backend();
        *slot.lock().unwrap() = Some(worker);
        assert_eq!(backend.convert(job(1), Purpose::LiveConversion), None);
        dropped.recv_timeout(TIMEOUT).unwrap();
    }

    #[test]
    fn stops_after_a_failure_to_load() {
        let (attempts, attempted) = channel();
        let (worker, completions) = worker(
            TIMEOUT,
            TIMEOUT,
            Box::new(move || {
                attempts.send(())?;
                Err("ファイルがない".into())
            }),
        );
        let mut backend = worker.backend();
        assert_eq!(backend.convert(job(1), Purpose::LiveConversion), None);
        attempted.recv_timeout(TIMEOUT).unwrap();
        // 無効になるまで、依頼は受け付けられる。
        while worker.shared.lock().is_enabled {
            thread::yield_now();
        }
        assert_eq!(backend.convert(job(2), Purpose::ExplicitConversion), None);
        assert!(completions.try_recv().is_err());
    }

    #[test]
    fn releases_an_idle_model() {
        let (loads, loaded) = channel();
        let (worker, completions) = worker(
            TIMEOUT,
            Duration::from_millis(1),
            Box::new(move || {
                loads.send(())?;
                Ok(Box::new(Suggests("京")))
            }),
        );
        let mut backend = worker.backend();
        for revision in 1..=2 {
            assert_eq!(
                backend.convert(job(revision), Purpose::LiveConversion),
                None
            );
            loaded.recv_timeout(TIMEOUT).unwrap();
            completions.recv_timeout(TIMEOUT).unwrap();
            while worker.is_ready() {
                thread::yield_now();
            }
        }
    }

    #[test]
    fn releases_the_model_when_disabled() {
        let (worker, completions) =
            worker(TIMEOUT, TIMEOUT, Box::new(|| Ok(Box::new(Suggests("京")))));
        let mut backend = worker.backend();
        assert_eq!(backend.convert(job(1), Purpose::LiveConversion), None);
        completions.recv_timeout(TIMEOUT).unwrap();
        worker.set_enabled(false);
        while worker.is_ready() {
            thread::yield_now();
        }
        assert_eq!(backend.convert(job(2), Purpose::LiveConversion), None);
    }
}
