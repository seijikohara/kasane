//! 設定画面のアプリを、利用者ごとに 1 つだけ動かす。
//!
//! 入力メニューの**設定…**は、動いている設定画面を手前に表示する。次の起動は、2 つ目のプロセスを
//! 作る。
//!
//! - バンドルの中の実行ファイルの、シェルからの起動
//! - `open -n` のコマンド
//! - 別のフォルダーにあるアプリの起動
//!
//! 設定画面が 2 つ動くと、一方でのローマ字の割り当ての取り消しが、もう一方での変更を失う。
//!
//! `LSMultipleInstancesProhibited` は使わない。複数の利用者が、同時に設定画面を開けなくなる
//! ためである。

use std::{
    fs::{File, TryLockError},
    io, iter, mem,
    os::unix::{fs::FileExt as _, process::CommandExt as _},
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use objc2::rc::Retained;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSBundle, NSComparisonResult, NSDate, NSString, NSTemporaryDirectory};

/// 別のプロセスがファイルをロックしてから、動いているアプリの一覧に加わるまでの、最長の時間。
const START_LIMIT: Duration = Duration::from_secs(10);
/// 終了する設定画面が、最後のウィンドウを閉じてからプロセスを終えるまでの、最長の時間。GPUI は、残りの
/// 処理を最大 200 ミリ秒待つ。
const QUIT_LIMIT: Duration = Duration::from_millis(500);
const CHECK_INTERVAL: Duration = Duration::from_millis(50);

/// 先に起動した設定画面を、手前に表示する。
///
/// 先に起動した設定画面がある場合は `true` を返す。呼び出し元は、プロセスを終了する。ない場合は、
/// プロセスが終わるまでファイルをロックする。ロックに失敗した場合は、理由をログに書き、`false` を
/// 返す。ウィンドウが 2 つ開く方が、開かないより害が少ないためである。
///
/// アプリのバンドルの外で動く実行ファイルは、識別子を持たないため、常に `false` を返す。開発中の
/// 実行ファイルを、インストールしたアプリと同時に動かせる。
#[must_use]
pub(super) fn show_earlier_instance() -> bool {
    let Some(identifier) = NSBundle::mainBundle().bundleIdentifier() else {
        return false;
    };
    let find = |id| find_instance(&identifier, |app| app.processIdentifier() == id);
    let search = || {
        find_running(
            || find_earlier_instance(&identifier),
            || lock_or_find(open_lock(&lock_file(&identifier))?, START_LIMIT, find),
        )
    };
    let runs = |app: &Retained<NSRunningApplication>| find(app.processIdentifier()).is_some();
    let Some(earlier) = find_staying(search, QUIT_LIMIT, runs) else {
        return false;
    };
    // 動いているアプリを開くと、macOS はウィンドウを手前に表示し、Dock から元に戻す。バンドルが
    // 同じ場合、macOS は、先に起動したプロセスではなく、実行中のプロセスを選ぶことがある。コマンドは、
    // 実行中のプロセスの終了を待つ。
    let shown = earlier
        .bundleURL()
        .and_then(|url| url.path())
        .map(|bundle| after_input("/usr/bin/open").arg(bundle.to_string()).spawn());
    match shown {
        // コマンドの入力は、実行中のプロセスと同時に終わる。
        Some(Ok(command)) => mem::forget(command),
        Some(Err(error)) => log::warn!("動いている設定画面を表示できない: {error}"),
        None => {}
    }
    true
}

/// 入力の終わりを待ってから、プログラムを動かすコマンドを返す。
///
/// 終わったプロセスが macOS の一覧から消えるまでには、少し時間がかかる。macOS は、終了するアプリと
/// 同じグループのプロセスを終わらせることがあるため、コマンドは自分のグループを持つ。
fn after_input(program: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "read -r _; sleep 0.1; exec \"$@\"", "sh", program])
        .stdin(Stdio::piped())
        .process_group(0);
    command
}

/// 終了の途中ではないアプリを探す。
///
/// 終了するアプリは、ウィンドウを閉じた後も、プロセスが終わるまで macOS の一覧に残る。`search` が
/// 見つけたアプリが `limit` の間に終わった場合は、もう一度探す。実行中のプロセスが、終わったアプリの
/// 代わりに残れる。
fn find_staying<T>(
    search: impl Fn() -> Option<T>,
    limit: Duration,
    runs: impl Fn(&T) -> bool,
) -> Option<T> {
    iter::from_fn(search).find(|app| {
        let start = Instant::now();
        while runs(app) {
            if start.elapsed() >= limit {
                return true;
            }
            thread::sleep(CHECK_INTERVAL);
        }
        false
    })
}

/// すでに動いているアプリを探す。
///
/// `find` は、macOS の一覧を調べる。`lock` は、一覧にまだないアプリも見つける。
fn find_running<T>(
    find: impl Fn() -> Option<T>,
    lock: impl FnOnce() -> io::Result<Option<T>>,
) -> Option<T> {
    find().or_else(|| {
        lock().unwrap_or_else(|error| {
            log::error!("設定画面が動いているかどうかを確かめられない: {error}");
            // 間に、別のプロセスがロックなしで起動した場合がある。
            find()
        })
    })
}

fn find_earlier_instance(identifier: &NSString) -> Option<Retained<NSRunningApplication>> {
    let own_launch = NSRunningApplication::currentApplication().launchDate();
    find_instance(identifier, |app| {
        is_earlier(app.launchDate().as_deref(), own_launch.as_deref())
    })
}

/// 同じアプリの別のプロセスのうち、`accepts` が `true` を返すものを探す。
fn find_instance(
    identifier: &NSString,
    accepts: impl Fn(&NSRunningApplication) -> bool,
) -> Option<Retained<NSRunningApplication>> {
    let own_id = i32::try_from(process::id()).ok()?;
    NSRunningApplication::runningApplicationsWithBundleIdentifier(identifier)
        .iter()
        .find(|app| app.processIdentifier() != own_id && accepts(app))
}

/// 別のプロセスが、実行中のプロセスより先に起動したかどうかを返す。
///
/// 入力メソッドとシェルが起動したプロセスは、起動の日時を持たない。また、`NSApplication` を作る
/// 前のプロセスは、macOS の一覧にない。一方の日時がない場合は、一覧にあるプロセスが先に起動して
/// いる。
fn is_earlier(launch: Option<&NSDate>, own_launch: Option<&NSDate>) -> bool {
    match (launch, own_launch) {
        (Some(launch), Some(own_launch)) => {
            launch.compare(own_launch) == NSComparisonResult::Ascending
        }
        _ => true,
    }
}

/// 動いているアプリがロックするファイルを返す。
///
/// ファイルは、利用者の一時フォルダーに置く。macOS は、起動の数日後にファイルを消す場合がある。
/// 数日後には、macOS の一覧にアプリがある。
fn lock_file(identifier: &NSString) -> PathBuf {
    Path::new(&NSTemporaryDirectory().to_string()).join(format!("{identifier}.lock"))
}

/// 動いているアプリがロックするファイルを開く。内容は変えない。
fn open_lock(file: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(file)
}

/// プロセスが終わるまでファイルをロックし、`None` を返す。
///
/// 同時に起動した 2 つのプロセスは、互いを探す時に、macOS の一覧にない。一方だけがロックを取得し、
/// プロセスの番号をファイルに書く。もう一方は、`find` が番号のアプリを返すか、ロックしたプロセスが
/// 終わるまで待つ。
///
/// # Errors
///
/// ディスクがロックに対応しない場合と、上限の時間まで `find` が何も返さない場合に失敗する。
fn lock_or_find<T>(
    lock: File,
    limit: Duration,
    find: impl Fn(i32) -> Option<T>,
) -> io::Result<Option<T>> {
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => {
                if let Err(error) = write_id(&lock) {
                    // 別のプロセスは、上限の時間まで待ってから、一覧をもう一度調べる。
                    log::error!("設定画面のプロセスの番号を書き込めない: {error}");
                }
                // ロックは、ファイルを閉じると終わる。macOS は、異常終了の時も、プロセスの
                // ファイルを閉じる。
                mem::forget(lock);
                return Ok(None);
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(error),
        }
        // ロックを待つプロセスは、ほかにもある場合がある。ロックしたプロセスだけが残る。
        if let Some(app) = read_id(&lock).and_then(&find) {
            return Ok(Some(app));
        }
        if start.elapsed() >= limit {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(CHECK_INTERVAL);
    }
}

fn write_id(lock: &File) -> io::Result<()> {
    lock.set_len(0)?;
    lock.write_all_at(process::id().to_string().as_bytes(), 0)
}

/// ファイルにあるプロセスの番号を返す。
///
/// ロックしたプロセスが番号を書くまで、ファイルは空であるか、終わったプロセスの番号を含む。
fn read_id(lock: &File) -> Option<i32> {
    // 最大の番号は 10 桁である。
    let mut text = [0; 10];
    let length = lock.read_at(&mut text, 0).ok()?;
    str::from_utf8(&text[..length]).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, fs};

    use super::*;

    #[test]
    fn an_executable_outside_a_bundle_has_no_earlier_instance() {
        assert!(!show_earlier_instance());
    }

    #[test]
    fn a_command_waits_for_the_end_of_its_input() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        let mut command = after_input("/usr/bin/touch").arg(&file).spawn().unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(command.try_wait().unwrap().is_none());
        assert!(!file.exists());
        // `wait` は、先に入力を閉じる。
        assert!(command.wait().unwrap().success());
        assert!(file.exists());
    }

    #[test]
    fn only_one_of_two_instances_is_earlier() {
        let first = NSDate::dateWithTimeIntervalSince1970(1.0);
        let second = NSDate::dateWithTimeIntervalSince1970(2.0);
        assert!(is_earlier(Some(&first), Some(&second)));
        assert!(!is_earlier(Some(&second), Some(&first)));
    }

    #[test]
    fn a_start_in_a_shell_finds_the_running_instance() {
        let date = NSDate::dateWithTimeIntervalSince1970(1.0);
        assert!(is_earlier(Some(&date), None));
        assert!(is_earlier(None, Some(&date)));
        assert!(is_earlier(None, None));
    }

    #[test]
    fn a_process_takes_the_place_of_an_app_that_quits() {
        let instances = Cell::new(vec!["quits"]);
        let search = || {
            let mut rest = instances.take();
            let app = rest.pop();
            instances.set(rest);
            app
        };
        let checks = Cell::new(0);
        let runs = |_: &_| {
            checks.set(checks.get() + 1);
            checks.get() < 3
        };
        assert_eq!(find_staying(search, QUIT_LIMIT, runs), None);
        assert_eq!(checks.get(), 3);
    }

    #[test]
    fn an_instance_that_runs_until_the_limit_stays() {
        let limit = Duration::from_millis(1);
        assert_eq!(find_staying(|| Some("runs"), limit, |_| true), Some("runs"));
        // 終了するアプリの代わりに、別のプロセスが残った。
        let searches = Cell::new(0);
        let search = || {
            searches.set(searches.get() + 1);
            Some(searches.get())
        };
        assert_eq!(find_staying(search, limit, |id| *id == 2), Some(2));
    }

    #[test]
    fn an_instance_in_the_list_needs_no_lock() {
        let lock = || panic!("終了するプロセスは、ファイルをロックしない");
        assert_eq!(find_running(|| Some("first"), lock), Some("first"));
    }

    #[test]
    fn a_process_starts_without_a_lock() {
        let error = || Err(io::ErrorKind::Unsupported.into());
        assert_eq!(find_running(|| None::<&str>, error), None);
        // 待つ間に、別のプロセスがロックなしで起動した。
        let searches = Cell::new(0);
        let find = || {
            searches.set(searches.get() + 1);
            (searches.get() == 2).then_some("other")
        };
        assert_eq!(find_running(find, error), Some("other"));
    }

    fn own_id() -> i32 {
        i32::try_from(process::id()).unwrap()
    }

    #[test]
    fn two_processes_open_the_same_file() {
        let identifier = NSString::from_str(&format!("instance-test-{}", process::id()));
        let file = lock_file(&identifier);
        let first = open_lock(&file).unwrap();
        first.try_lock().unwrap();
        write_id(&first).unwrap();
        let second = open_lock(&lock_file(&identifier)).unwrap();
        fs::remove_file(&file).unwrap();
        assert!(matches!(second.try_lock(), Err(TryLockError::WouldBlock)));
        assert_eq!(read_id(&second), Some(own_id()));
    }

    #[test]
    fn only_one_of_two_starts_at_the_same_time_gets_the_lock() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let nothing = |_| None::<&str>;
        let lock = file.reopen().unwrap();
        assert_eq!(lock_or_find(lock, START_LIMIT, nothing).unwrap(), None);
        // 2 つ目のプロセスは、macOS の一覧に 1 つ目のプロセスが加わるまで待つ。
        let checks = Cell::new(0);
        let find = |id| {
            assert_eq!(id, own_id(), "ロックしたプロセスだけが残る");
            checks.set(checks.get() + 1);
            (checks.get() == 3).then_some("first")
        };
        let found = lock_or_find(file.reopen().unwrap(), START_LIMIT, find).unwrap();
        assert_eq!((found, checks.get()), (Some("first"), 3));
    }

    #[test]
    fn a_process_starts_after_the_end_of_the_first_one() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let first = file.reopen().unwrap();
        first.try_lock().unwrap();
        // 1 つ目のプロセスの番号は、桁が多い場合がある。
        first.write_all_at(b"1234567890", 0).unwrap();
        let first = Cell::new(Some(first));
        let find = |id| {
            assert_eq!(id, 1_234_567_890);
            drop(first.take());
            None::<&str>
        };
        let found = lock_or_find(file.reopen().unwrap(), START_LIMIT, find).unwrap();
        assert_eq!(found, None);
        assert_eq!(read_id(file.as_file()), Some(own_id()));
    }

    #[test]
    fn a_process_keeps_the_lock_on_a_full_disk() {
        let file = tempfile::NamedTempFile::new().unwrap();
        // 書き込みの権限がないファイルは、空きのないディスクのファイルと同じように失敗する。
        let lock = File::open(file.path()).unwrap();
        let nothing = |_| None::<&str>;
        assert_eq!(lock_or_find(lock, START_LIMIT, nothing).unwrap(), None);
        let result = file.as_file().try_lock();
        assert!(matches!(result, Err(TryLockError::WouldBlock)));
    }

    #[test]
    fn a_process_does_not_wait_longer_than_the_limit() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let first = file.reopen().unwrap();
        first.try_lock().unwrap();
        // 1 つ目のプロセスは、番号を書く前に止まった。
        let find = |_| -> Option<&str> { panic!("ファイルに番号がない") };
        let error = lock_or_find(file.reopen().unwrap(), Duration::ZERO, find).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}
