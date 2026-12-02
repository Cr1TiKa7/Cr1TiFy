//! The media keys of the keyboard (play/pause, next, previous) work while the window is in
//! the background. Windows hands them to one program at a time, so the window asks for them
//! with a global hotkey and turns them into the same actions as the buttons of the player bar.

use eframe::egui;
use tokio::sync::mpsc;

use crate::tui::app::{MediaKey, Msg};

/// Starts listening for the media keys. Does nothing off Windows, or when another program
/// already holds a key (that key then keeps working in that program).
pub fn listen(tx: mpsc::UnboundedSender<Msg>, ctx: egui::Context) {
    #[cfg(windows)]
    std::thread::spawn(move || win::run(tx, ctx));
    #[cfg(not(windows))]
    let _ = (tx, ctx);
}

#[cfg(windows)]
mod win {
    use std::ptr::null_mut;

    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK},
        WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY},
    };

    use super::*;

    const KEYS: [(i32, u16, MediaKey); 3] = [
        (1, VK_MEDIA_PLAY_PAUSE, MediaKey::PlayPause),
        (2, VK_MEDIA_NEXT_TRACK, MediaKey::Next),
        (3, VK_MEDIA_PREV_TRACK, MediaKey::Previous),
    ];

    pub fn run(tx: mpsc::UnboundedSender<Msg>, ctx: egui::Context) {
        // SAFETY: plain Win32 calls on this thread, which owns its message queue.
        unsafe {
            for (id, vk, _) in KEYS {
                // A key that is taken is left out.
                RegisterHotKey(null_mut(), id, MOD_NOREPEAT, vk as u32);
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY
                    && let Some((_, _, key)) = KEYS.iter().find(|(id, _, _)| *id as usize == msg.wParam)
                {
                    if tx.send(Msg::Media(*key)).is_err() {
                        break;
                    }
                    // The window may be idle: wake it up to act on the key.
                    ctx.request_repaint();
                }
            }
        }
    }
}
