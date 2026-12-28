//! macOS への入力メソッドの登録。
//!
//! 入力ソースの API は Carbon の Text Input Source Services にある。objc2 に対応する
//! crate がないため、必要な関数だけを宣言する。

use std::{ffi::c_void, ptr::NonNull};

use anyhow::{Context as _, Result, ensure};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFURL};
use objc2_foundation::NSBundle;

/// 日本語入力のモードの識別子。
pub const JAPANESE_MODE: &str = "com.apple.inputmethod.Japanese";
/// 英数入力のモードの識別子。
pub const ROMAN_MODE: &str = "com.apple.inputmethod.Roman";

/// Text Input Source Services が成功を表す値。
const NO_ERROR: i32 = 0;

/// 入力ソース。`TISInputSourceRef` に対応する。
type InputSource = NonNull<c_void>;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyBundleID: &'static CFString;
    static kTISPropertyInputSourceIsEnabled: &'static CFString;

    fn TISRegisterInputSource(location: &CFURL) -> i32;
    fn TISCreateInputSourceList(
        properties: Option<&CFDictionary>,
        include_all_installed: u8,
    ) -> Option<NonNull<CFArray>>;
    fn TISEnableInputSource(source: InputSource) -> i32;
    fn TISGetInputSourceProperty(source: InputSource, key: &CFString) -> Option<NonNull<c_void>>;
    fn IsSecureEventInputEnabled() -> u8;
}

/// パスワードなどの、保護された入力の最中かどうかを返す。
#[must_use]
pub fn is_secure_input() -> bool {
    // SAFETY: 引数のない関数であり、いつでも呼び出せる。
    unsafe { IsSecureEventInputEnabled() != 0 }
}

/// アプリの入力ソースの一覧。
struct InputSources(CFRetained<CFArray>);

impl InputSources {
    fn of_bundle(identifier: &str) -> Option<Self> {
        let identifier = CFString::from_str(identifier);
        // SAFETY: Carbon が定義する定数である。
        let key = unsafe { kTISPropertyBundleID };
        let filter = CFDictionary::from_slices(&[key], &[&*identifier]);
        // SAFETY: 辞書のキーと値は、API が指定する型である。戻り値の所有権は、呼び出し側
        // にある。
        unsafe {
            let list = TISCreateInputSourceList(Some(filter.as_opaque()), 1)?;
            Some(Self(CFRetained::from_raw(list)))
        }
    }

    fn iter(&self) -> impl Iterator<Item = InputSource> {
        (0..self.0.count()).filter_map(|index| {
            // SAFETY: 添字は一覧の範囲にある。要素は、一覧が有効な間、有効である。
            let source = unsafe { self.0.value_at_index(index) };
            NonNull::new(source.cast_mut())
        })
    }
}

fn is_enabled(source: InputSource) -> bool {
    // SAFETY: プロパティの値は CFBoolean である。入力ソースは有効である。
    unsafe {
        TISGetInputSourceProperty(source, kTISPropertyInputSourceIsEnabled)
            .is_some_and(|value| value.cast::<CFBoolean>().as_ref().as_bool())
    }
}

/// 入力ソースとして有効かどうかを返す。
#[must_use]
pub fn is_registered() -> bool {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .and_then(|identifier| InputSources::of_bundle(&identifier.to_string()))
        .is_some_and(|sources| sources.iter().any(is_enabled))
}

/// 実行中のアプリを登録し、入力ソースとして有効にする。
///
/// # Errors
///
/// アプリのバンドルの外で動いている場合と、macOS が登録を拒否した場合にエラーを返す。
pub fn register() -> Result<()> {
    let bundle = NSBundle::mainBundle();
    let identifier = bundle
        .bundleIdentifier()
        .context("アプリのバンドルから起動していない")?;
    let bundle = bundle.bundlePath().to_string();
    let url = CFURL::from_directory_path(&bundle)
        .with_context(|| format!("アプリの場所を読み取れない: {bundle}"))?;
    // SAFETY: 有効な URL を渡す。
    let status = unsafe { TISRegisterInputSource(&url) };
    ensure!(status == NO_ERROR, "登録に失敗した(エラー {status})");

    let sources = InputSources::of_bundle(&identifier.to_string());
    let mut count = 0;
    for source in sources.iter().flat_map(InputSources::iter) {
        count += 1;
        if !is_enabled(source) {
            // SAFETY: 入力ソースは、一覧が有効な間、有効である。
            let status = unsafe { TISEnableInputSource(source) };
            ensure!(status == NO_ERROR, "有効化に失敗した(エラー {status})");
        }
    }
    ensure!(
        count > 0,
        "登録した入力ソースが見つからない。ログアウトしてから、もう一度実行する"
    );
    Ok(())
}
