//! 一時的な調査。VoiceOver の動作を比べる。
#![allow(missing_docs, unsafe_code, clippy::all, clippy::pedantic, clippy::nursery)]

use std::io::Write as _;

use objc2::{
    ClassType as _, msg_send,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{NSApplication, NSWindow, NSWorkspace};
use objc2_foundation::MainThreadMarker;

pub(super) fn variant() -> String {
    std::fs::read_to_string("/tmp/kasane-variant").unwrap_or_default().trim().to_owned()
}

pub(super) fn note(text: &str) {
    let Some(main_thread) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main_thread);
    let front: Option<objc2::rc::Retained<AnyObject>> =
        unsafe { msg_send![&NSWorkspace::sharedWorkspace(), frontmostApplication] };
    let front: String = front
        .and_then(|front| unsafe {
            let name: Option<objc2::rc::Retained<objc2_foundation::NSString>> =
                msg_send![&front, localizedName];
            name.map(|name| name.to_string())
        })
        .unwrap_or_default();
    let is_active: bool = unsafe { msg_send![&app, isActive] };
    let key: Option<objc2::rc::Retained<NSWindow>> = unsafe { msg_send![&app, keyWindow] };
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        % 1_000_000;
    if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open("/tmp/kasane-events.log")
    {
        let _ = writeln!(
            file,
            "{time} {text} / active={is_active} key={} front={front}",
            key.is_some()
        );
    }
}

extern "C-unwind" fn no(_: &AnyObject, _: Sel) -> Bool {
    Bool::NO
}

pub(super) fn apply(window: &NSWindow) {
    let variant = variant();
    note(&format!("open variant={variant}"));
    if variant.contains("hidden") {
        let _: () = unsafe { msg_send![window, setAccessibilityElement: false] };
        let _: () = unsafe { msg_send![window, setAccessibilityHidden: true] };
    }
    if variant.contains("nokey") {
        let object: &AnyObject = window.as_ref();
        let superclass: &AnyClass = object.class();
        let mut builder = ClassBuilder::new(c"KasaneProbePanel", superclass).unwrap();
        unsafe {
            builder.add_method(sel!(canBecomeKeyWindow), no as extern "C-unwind" fn(_, _) -> _);
            builder.add_method(sel!(canBecomeMainWindow), no as extern "C-unwind" fn(_, _) -> _);
            AnyObject::set_class(object, builder.register());
        }
    }
    let _ = NSWindow::class();
}
