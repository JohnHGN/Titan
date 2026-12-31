#![cfg(target_os = "macos")]

use objc2::runtime::AnyObject;
use objc2_app_kit::{NSFloatingWindowLevel, NSWindowCollectionBehavior, NSWindowStyleMask};

/// Configures a Tauri NSWindow as a non-activating floating NSPanel equivalent so clicking
/// the Valhalla Orb never steals keyboard focus from the active macOS application.
pub fn apply_no_activate_orb(ns_window_ptr: *mut std::ffi::c_void) {
    if ns_window_ptr.is_null() {
        return;
    }
    unsafe {
        let win: &AnyObject = &*(ns_window_ptr as *const AnyObject);
        let style: usize = objc2::msg_send![win, styleMask];
        let next = style | NSWindowStyleMask::NonActivatingPanel.bits();
        let _: () = objc2::msg_send![win, setStyleMask: next];
        let _: () = objc2::msg_send![win, setLevel: NSFloatingWindowLevel];
        let behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary;
        let _: () = objc2::msg_send![win, setCollectionBehavior: behavior];
        let _: () = objc2::msg_send![win, setHidesOnDeactivate: false];
    }
}

pub fn apply_click_through_pill(ns_window_ptr: *mut std::ffi::c_void) {
    apply_no_activate_orb(ns_window_ptr);
    if ns_window_ptr.is_null() {
        return;
    }
    unsafe {
        let win: &AnyObject = &*(ns_window_ptr as *const AnyObject);
        let _: () = objc2::msg_send![win, setIgnoresMouseEvents: true];
    }
}
