//! macOS への入力メソッドの登録。
//!
//! 入力ソースの API は Carbon の Text Input Source Services にある。objc2 に対応する
//! crate がないため、必要な関数だけを宣言する。
//!
//! Carbon の関数は、メインスレッドで呼び出す必要がある。公開する関数は、条件を満たす証拠と
//! して [`MainThreadMarker`] を受け取る。

use std::{ffi::c_void, marker::PhantomData, path::Path, ptr::NonNull};

use anyhow::{Context as _, Result, ensure};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWorkspace,
};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFURL};
use objc2_foundation::{MainThreadMarker, NSOperatingSystemVersion, NSProcessInfo, NSString};

use crate::bundle;

/// 日本語入力のモードの識別子。
pub const JAPANESE_MODE: &str = "com.apple.inputmethod.Japanese";
/// 英数入力のモードの識別子。
pub const ROMAN_MODE: &str = "com.apple.inputmethod.Roman";

/// 入力ソースを追加する、システム設定の画面。
pub const KEYBOARD_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.Keyboard-Settings.extension";

/// システム設定のアプリの識別子。
const SYSTEM_SETTINGS: &str = "com.apple.systempreferences";

/// macOS が入力メソッドを探すディレクトリ。ホームディレクトリの下と、ルートの下にある。
const INSTALLATION_DIRECTORY: &str = "Library/Input Methods";

/// 入力ソースへの追加で、許可を求めない最初の版。
const FIRST_VERSION_WITHOUT_PERMISSION: NSOperatingSystemVersion = NSOperatingSystemVersion {
    majorVersion: 27,
    minorVersion: 0,
    patchVersion: 0,
};

/// Text Input Source Services が成功を表す値。
const NO_ERROR: i32 = 0;

/// 入力ソース。一覧が有効な間だけ使える。
#[derive(Clone, Copy)]
struct InputSource<'a> {
    /// `TISInputSourceRef` の値。
    source: NonNull<c_void>,
    sources: PhantomData<&'a InputSources>,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyBundleID: &'static CFString;
    static kTISPropertyInputSourceIsEnabled: &'static CFString;

    fn TISRegisterInputSource(location: &CFURL) -> i32;
    fn TISCreateInputSourceList(
        properties: Option<&CFDictionary>,
        include_all_installed: u8,
    ) -> Option<NonNull<CFArray>>;
    fn TISEnableInputSource(source: NonNull<c_void>) -> i32;
    fn TISGetInputSourceProperty(
        source: NonNull<c_void>,
        key: &CFString,
    ) -> Option<NonNull<c_void>>;
    fn IsSecureEventInputEnabled() -> u8;
}

/// パスワードなどの、保護された入力の最中かどうかを返す。
#[must_use]
pub fn is_secure_input(_: MainThreadMarker) -> bool {
    // SAFETY: 引数のない関数であり、メインスレッドで呼び出す。
    unsafe { IsSecureEventInputEnabled() != 0 }
}

/// 一覧に含める入力ソース。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// 利用者が追加した入力ソース。
    Enabled,
    /// 設置済みの、すべての入力ソース。
    Installed,
}

/// アプリの入力ソースの一覧。
struct InputSources(CFRetained<CFArray>);

impl InputSources {
    fn of_bundle(identifier: &str, scope: Scope, _: MainThreadMarker) -> Option<Self> {
        let identifier = CFString::from_str(identifier);
        // SAFETY: Carbon が定義する定数である。
        let key = unsafe { kTISPropertyBundleID };
        let filter = CFDictionary::from_slices(&[key], &[&*identifier]);
        // SAFETY: メインスレッドで呼び出す。辞書のキーと値は、API が指定する型である。
        // 戻り値の所有権は、呼び出し側にある。
        unsafe {
            let list = TISCreateInputSourceList(
                Some(filter.as_opaque()),
                u8::from(scope == Scope::Installed),
            )?;
            Some(Self(CFRetained::from_raw(list)))
        }
    }

    fn iter(&self) -> impl Iterator<Item = InputSource<'_>> {
        (0..self.0.count()).filter_map(|index| {
            // SAFETY: 添字は一覧の範囲にある。
            let source = unsafe { self.0.value_at_index(index) };
            Some(InputSource {
                source: NonNull::new(source.cast_mut())?,
                sources: PhantomData,
            })
        })
    }
}

impl InputSource<'_> {
    /// 有効かどうかのプロパティを返す。
    ///
    /// macOS は、利用者が追加していない入力モードにも `true` を返す。追加済みかどうかの判定
    /// には、[`is_added`] を使う。
    fn is_marked_as_enabled(self, _: MainThreadMarker) -> bool {
        // SAFETY: メインスレッドで呼び出す。入力ソースは、借用している一覧が保持する。
        // プロパティの値は CFBoolean であり、入力ソースが有効な間、有効である。
        unsafe {
            TISGetInputSourceProperty(self.source, kTISPropertyInputSourceIsEnabled)
                .is_some_and(|value| value.cast::<CFBoolean>().as_ref().as_bool())
        }
    }

    /// 入力ソースへの追加を要求し、macOS が返す値を返す。
    fn enable(self, _: MainThreadMarker) -> i32 {
        // SAFETY: メインスレッドで呼び出す。入力ソースは、借用している一覧が保持する。
        unsafe { TISEnableInputSource(self.source) }
    }
}

/// macOS が入力メソッドを探すディレクトリに、アプリがあるかどうかを返す。
#[must_use]
pub fn is_installed() -> bool {
    Path::new(&bundle::input_method().bundlePath().to_string())
        .parent()
        .is_some_and(|directory| directory.ends_with(INSTALLATION_DIRECTORY))
}

/// 利用者が、アプリを入力ソースに追加したかどうかを返す。
#[must_use]
pub fn is_added(main_thread: MainThreadMarker) -> bool {
    bundle::input_method()
        .bundleIdentifier()
        .and_then(|identifier| {
            InputSources::of_bundle(&identifier.to_string(), Scope::Enabled, main_thread)
        })
        .is_some_and(|sources| sources.iter().next().is_some())
}

/// 入力ソースへの追加の許可を求めるシステム設定を、手前に表示するように依頼する。
///
/// 許可を求める画面は、後から開いたウィンドウの後ろに隠れるためである。macOS が依頼を受け付けた
/// 場合は `true` を返す。許可を求めない版の macOS と、システム設定が起動していない場合は
/// `false` を返す。
#[must_use]
pub fn show_permission_request(main_thread: MainThreadMarker) -> bool {
    if !asks_for_permission() {
        return false;
    }
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        SYSTEM_SETTINGS,
    ))
    .iter()
    .find(|settings| settings.isFinishedLaunching())
    .is_some_and(|settings| {
        NSApplication::sharedApplication(main_thread).yieldActivationToApplication(&settings);
        settings.activateFromApplication_options(
            &NSRunningApplication::currentApplication(),
            NSApplicationActivationOptions::empty(),
        )
    })
}

/// システム設定が、手前のアプリであるかどうかを返す。
#[must_use]
pub fn is_system_settings_in_front() -> bool {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|application| application.bundleIdentifier())
        .is_some_and(|identifier| identifier.to_string() == SYSTEM_SETTINGS)
}

/// 入力ソースへの追加で、macOS が利用者に許可を求めるかどうかを返す。
#[must_use]
pub fn asks_for_permission() -> bool {
    !NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(FIRST_VERSION_WITHOUT_PERMISSION)
}

/// アプリを macOS に登録し、入力ソースへの追加を要求する。
///
/// 追加できたかどうかを返す。macOS 15 以降の `TISEnableInputSource` は、成功を返しても
/// 入力ソースを追加しない。代わりに、システム設定のキーボードの画面を開く。macOS 15 と
/// macOS 26 は、システム設定で利用者に許可を求める。macOS 27 は許可を求めないため、利用者が
/// 入力ソースの一覧に追加する。
///
/// # Errors
///
/// アプリのバンドルの外で動いている場合と、macOS が登録を拒否した場合にエラーを返す。
pub fn register(main_thread: MainThreadMarker) -> Result<bool> {
    let bundle = bundle::input_method();
    let identifier = bundle
        .bundleIdentifier()
        .context("アプリのバンドルから起動していない")?;
    let bundle = bundle.bundlePath().to_string();
    let url = CFURL::from_directory_path(&bundle)
        .with_context(|| format!("アプリの場所を読み取れない: {bundle}"))?;
    // SAFETY: メインスレッドで呼び出し、有効な URL を渡す。
    let status = unsafe { TISRegisterInputSource(&url) };
    ensure!(status == NO_ERROR, "登録に失敗した(エラー {status})");

    let sources = InputSources::of_bundle(&identifier.to_string(), Scope::Installed, main_thread);
    let mut count = 0;
    for source in sources.iter().flat_map(InputSources::iter) {
        count += 1;
        if !source.is_marked_as_enabled(main_thread) {
            let status = source.enable(main_thread);
            ensure!(status == NO_ERROR, "追加に失敗した(エラー {status})");
        }
    }
    ensure!(
        count > 0,
        "登録した入力ソースが見つからない。ログアウトしてから、もう一度実行する"
    );
    Ok(is_added(main_thread))
}
