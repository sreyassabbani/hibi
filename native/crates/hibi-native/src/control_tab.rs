//! Ctrl+Tab on macOS.
//!
//! AppKit keeps Ctrl+Tab and Ctrl+Shift+Tab for moving between controls, so the window of an
//! active app never gets them. This takes them as they enter the app, before AppKit looks.

use std::ptr::{self, NonNull};

use block2::RcBlock;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};
use rune::{AppHandle, Key, KeyEvent, Mods};

use crate::{State, commands};

const TAB: u16 = 48;

/// Sends Ctrl+Tab through the window's ordinary shortcuts. Call it once, on the main thread.
pub fn watch(app: AppHandle<State>) {
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit passes a live event, on the main thread.
        let (code, flags) = unsafe { (event.as_ref().keyCode(), event.as_ref().modifierFlags()) };
        let held = |flag| flags.contains(flag);
        let other = held(NSEventModifierFlags::Command) || held(NSEventModifierFlags::Option);
        if code != TAB || !held(NSEventModifierFlags::Control) || other {
            return event.as_ptr();
        }
        let shift = held(NSEventModifierFlags::Shift);
        let _ = app.update(move |s: &mut State, tx| {
            let event = KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    shift,
                    ..Mods::CTRL
                },
            };
            commands::on_key(s, &event, tx);
        });
        ptr::null_mut()
    });
    // SAFETY: the handler matches the block AppKit expects and returns the event or nil.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler)
    };
    // It stays for as long as the app runs.
    std::mem::forget(monitor);
}
