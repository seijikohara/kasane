//! スクリーンリーダーへの通知と、macOS のアクセシビリティの設定。

use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{
    NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
    NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey,
    NSAccessibilityPriorityLevel, NSApplication, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSDictionary, NSNumber, NSString};

/// 読み上げの依頼が、スクリーンリーダーに届くかどうかを返す。
///
/// VoiceOver は、手前のアプリの依頼だけを読み上げる。
#[must_use]
pub fn can_announce(main_thread: MainThreadMarker) -> bool {
    NSApplication::sharedApplication(main_thread).isActive()
}

/// 文の読み上げを依頼する。[`can_announce`] が `false` の間は届かない。
///
/// キーボードの操作の対象ではない部分が変わった時に使う。GPUI は、内容の変化を通知する方法を
/// 持たない。
pub fn announce(text: &str, main_thread: MainThreadMarker) {
    let text = NSString::from_str(text);
    let priority = NSNumber::new_isize(NSAccessibilityPriorityLevel::High.0);
    // SAFETY: AppKit が定義する定数である。
    let (announcement, priority_key, notification) = unsafe {
        (
            NSAccessibilityAnnouncementKey,
            NSAccessibilityPriorityKey,
            NSAccessibilityAnnouncementRequestedNotification,
        )
    };
    let information: Retained<NSDictionary<NSString, AnyObject>> =
        NSDictionary::from_slices(&[announcement, priority_key], &[&*text, &*priority]);
    let application = NSApplication::sharedApplication(main_thread);
    // SAFETY: アプリの要素は、読み上げの依頼を通知できる。辞書は、AppKit が定義するキーと、
    // キーに対応する型の値を持つ。
    unsafe {
        NSAccessibilityPostNotificationWithUserInfo(&application, notification, Some(&information));
    }
}

/// VoiceOver が動いているかどうかを返す。
#[must_use]
pub fn is_voice_over_enabled() -> bool {
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}

/// macOS の「コントラストを上げる」が有効かどうかを返す。
#[must_use]
pub fn increases_contrast() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast()
}

/// macOS の「視差効果を減らす」が有効かどうかを返す。
#[must_use]
pub fn reduces_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}
