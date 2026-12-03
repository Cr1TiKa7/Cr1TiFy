//! The tray icon. Closing the window hides it and the music plays on, the icon in the
//! notification area brings it back or controls the player. The icon lives on a thread of
//! its own with a hidden window that receives the clicks. Play, next and previous go the same
//! way as the media keys, "Show" and "Quit" are put in a small queue the window reads.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use eframe::egui;
use tokio::sync::mpsc;

use super::*;
use crate::tui::app::Msg;

/// What the menu of the icon asks of the window, besides the player keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Show,
    Quit,
    /// Start the sleep timer for this many minutes, 0 turns it off.
    Sleep(u32),
}

static PENDING: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
static TIP: Mutex<String> = Mutex::new(String::new());
/// The minutes the sleep timer has left, 0 when it is off, for the menu of the icon.
static SLEEP_LEFT: AtomicU32 = AtomicU32::new(0);

pub(super) fn push(cmd: Cmd) {
    if let Ok(mut q) = PENDING.lock() {
        q.push(cmd);
    }
}

/// The commands that arrived since the last call.
pub fn take() -> Vec<Cmd> {
    PENDING.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// Whether there is an icon the window can come back from. Off Windows there is none, and
/// then closing the window quits.
pub const AVAILABLE: bool = cfg!(windows);

/// Puts the icon into the notification area.
pub fn start(tx: mpsc::UnboundedSender<Msg>, ctx: egui::Context) {
    #[cfg(windows)]
    std::thread::spawn(move || win::run(tx, ctx));
    #[cfg(not(windows))]
    let _ = (tx, ctx);
}

/// The text that shows when the pointer rests on the icon.
pub fn set_tooltip(text: &str) {
    if let Ok(mut tip) = TIP.lock() {
        *tip = text.to_owned();
    }
    #[cfg(windows)]
    win::refresh_tooltip();
}

/// Takes the icon away, so that it does not stay behind in the area after the program ends.
pub fn remove() {
    #[cfg(windows)]
    win::remove();
}

/// Tells the menu of the icon how long the sleep timer has left.
pub fn set_sleep_left(minutes: u32) {
    SLEEP_LEFT.store(minutes, Ordering::Relaxed);
}

fn file(name: &str) -> Option<std::path::PathBuf> {
    crate::equalizer::config_dir().map(|d| d.join(name))
}

fn load_flag(name: &str) -> bool {
    file(name).and_then(|p| std::fs::read_to_string(p).ok()).is_none_or(|t| t.trim() != "off")
}

fn save_flag(name: &str, on: bool) {
    if cfg!(test) {
        return;
    }
    if let Some(path) = file(name) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, if on { "on" } else { "off" });
    }
}

/// Whether closing the window keeps the program in the tray (it does, until switched off).
pub(super) fn load_keep() -> bool {
    load_flag("gui-tray.txt")
}

pub(super) fn save_keep(on: bool) {
    save_flag("gui-tray.txt", on);
}

/// Whether a new song shows a notice while the window is hidden (it does, until switched off).
pub(super) fn load_song_toast() -> bool {
    load_flag("gui-tray-songs.txt")
}

pub(super) fn save_song_toast(on: bool) {
    save_flag("gui-tray-songs.txt", on);
}

/// The notice for a song that starts while the window is hidden: its title and a line with
/// the artists and the album.
pub(super) fn song_notice(track: &crate::models::Track) -> (String, String) {
    let line = match track.album.as_ref().map(|a| a.name.as_str()).filter(|a| !a.is_empty()) {
        Some(album) => format!("{} - {album}", track.artist_names()),
        None => track.artist_names(),
    };
    (track.name.clone(), line)
}

/// The tooltip of the icon for the song that plays.
pub(super) fn tooltip_for(track: Option<&crate::models::Track>) -> String {
    match track {
        Some(t) => format!("{} - {}", t.name, t.artist_names()),
        None => "Cr1TiFy".to_owned(),
    }
}

impl GuiApp {
    /// Runs before every frame, and while the window is hidden. It takes what the icon asks
    /// for, hides the window instead of closing it, and keeps the player going while the
    /// window is away.
    pub(super) fn tray_logic(&mut self, ctx: &egui::Context) {
        if !self.tray_started && !cfg!(test) {
            self.tray_started = true;
            start(self.tx.clone(), ctx.clone());
        }
        for cmd in take() {
            match cmd {
                Cmd::Show => self.show_from_tray(ctx),
                Cmd::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Cmd::Sleep(minutes) => self.run_command(palette_view::Cmd::Sleep(minutes)),
            }
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing && self.keep_in_tray && AVAILABLE && !self.quitting && !self.relaunch {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(ctx);
        }
        if self.in_tray {
            // No frame is drawn, so what the frame normally does for the player is done here.
            self.pump(ctx);
            self.pump_plugins();
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        let left = self.sleep_at.map_or(0, |at| at.saturating_duration_since(Instant::now()).as_secs().div_ceil(60) as u32);
        set_sleep_left(left);
        let uri = self.app.current_track().map(|t| t.uri.clone());
        if uri != self.toast_last {
            if self.in_tray
                && self.toast_songs
                && self.app.is_playing()
                && !cfg!(test)
                && let Some(track) = self.app.current_track()
            {
                let (title, body) = song_notice(track);
                toast::show(title, body);
            }
            self.toast_last = uri;
        }
        let tip = tooltip_for(self.app.current_track());
        if tip != self.tray_tip {
            set_tooltip(&tip);
            self.tray_tip = tip;
        }
    }

    pub(super) fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.in_tray = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    pub(super) fn show_from_tray(&mut self, ctx: &egui::Context) {
        self.in_tray = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

#[cfg(windows)]
mod win {
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, HWND_MESSAGE,
        IDI_APPLICATION, LoadIconW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
        TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_LBUTTONDBLCLK,
        WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
    };

    use super::*;
    use crate::tui::app::MediaKey;

    const WM_TRAY: u32 = WM_APP + 1;
    const WM_TIP: u32 = WM_APP + 2;
    const ICON_ID: u32 = 1;

    const SHOW: usize = 1;
    const PLAY: usize = 2;
    const NEXT: usize = 3;
    const PREVIOUS: usize = 4;
    const QUIT: usize = 5;
    const SLEEP_OFF: usize = 10;
    /// The ids of the sleep timer choices, their minutes in the same order.
    const SLEEP_IDS: [(usize, u32); 3] = [(11, 15), (12, 30), (13, 60)];

    pub static ADDED: AtomicBool = AtomicBool::new(false);
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static LINK: OnceLock<(mpsc::UnboundedSender<Msg>, egui::Context)> = OnceLock::new();

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn hwnd() -> HWND {
        WINDOW.load(Ordering::Acquire) as HWND
    }

    /// The icon data for the one icon of the program, with the tooltip filled in.
    unsafe fn data(hwnd: HWND, flags: u32) -> NOTIFYICONDATAW {
        // SAFETY: the structure is plain data, all zero is a valid empty value.
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = ICON_ID;
        nid.uFlags = flags;
        if flags & NIF_TIP != 0 {
            let tip = TIP.lock().map(|t| t.clone()).unwrap_or_default();
            let tip = if tip.is_empty() { "Cr1TiFy".to_owned() } else { tip };
            // The field holds 127 characters and the end mark.
            let units: Vec<u16> = tip.encode_utf16().take(127).collect();
            nid.szTip[..units.len()].copy_from_slice(&units);
        }
        nid
    }

    unsafe fn add(hwnd: HWND) {
        // SAFETY: Win32 calls with a window of this thread and a structure that is filled in.
        unsafe {
            let mut nid = data(hwnd, NIF_MESSAGE | NIF_ICON | NIF_TIP);
            nid.uCallbackMessage = WM_TRAY;
            // The program icon is the resource with the number 1 (see build.rs).
            let mut icon = LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance::<u16>(1));
            if icon.is_null() {
                icon = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            nid.hIcon = icon;
            ADDED.store(Shell_NotifyIconW(NIM_ADD, &nid) != 0, Ordering::Release);
        }
    }

    pub fn refresh_tooltip() {
        let h = hwnd();
        if !h.is_null() {
            // SAFETY: posting to a window is allowed from any thread.
            unsafe { PostMessageW(h, WM_TIP, 0, 0) };
        }
    }

    pub fn remove() {
        let h = hwnd();
        if !h.is_null() {
            // SAFETY: deleting an icon by its window and id works from any thread.
            unsafe {
                let nid = data(h, 0);
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
    }

    fn wake() {
        if let Some((_, ctx)) = LINK.get() {
            ctx.request_repaint();
        }
    }

    fn player(key: MediaKey) {
        if let Some((tx, _)) = LINK.get() {
            let _ = tx.send(Msg::Media(key));
        }
        wake();
    }

    unsafe fn menu(hwnd: HWND) {
        // SAFETY: a popup menu made and thrown away on this thread.
        unsafe {
            let menu = CreatePopupMenu();
            let left = SLEEP_LEFT.load(Ordering::Relaxed);
            let mut items = vec![(SHOW, "Show Cr1TiFy".to_owned()), (0, String::new()), (PLAY, "Play / Pause".into()), (NEXT, "Next".into()), (PREVIOUS, "Previous".into()), (0, String::new())];
            if left > 0 {
                items.push((SLEEP_OFF, format!("Sleep timer: turn off ({left} min left)")));
            } else {
                items.extend(SLEEP_IDS.iter().map(|(id, minutes)| (*id, format!("Sleep timer: pause in {minutes} minutes"))));
            }
            items.extend([(0, String::new()), (QUIT, "Quit".into())]);
            for (id, text) in items {
                if id == 0 {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                } else {
                    AppendMenuW(menu, MF_STRING, id, wide(&text).as_ptr());
                }
            }
            let mut at = POINT { x: 0, y: 0 };
            GetCursorPos(&mut at);
            // Without this the menu does not close when the user clicks elsewhere.
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, at.x, at.y, 0, hwnd, null()) as usize;
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match chosen {
                SHOW => {
                    push(Cmd::Show);
                    wake();
                }
                PLAY => player(MediaKey::PlayPause),
                NEXT => player(MediaKey::Next),
                PREVIOUS => player(MediaKey::Previous),
                QUIT => {
                    push(Cmd::Quit);
                    wake();
                }
                SLEEP_OFF => {
                    push(Cmd::Sleep(0));
                    wake();
                }
                other => {
                    if let Some((_, minutes)) = SLEEP_IDS.iter().find(|(id, _)| *id == other) {
                        push(Cmd::Sleep(*minutes));
                        wake();
                    }
                }
            }
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: called by the system on the thread that made the window.
        unsafe {
            match message {
                WM_TRAY => match (lparam as u32) & 0xFFFF {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        push(Cmd::Show);
                        wake();
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
                    _ => {}
                },
                WM_TIP => {
                    let nid = data(hwnd, NIF_TIP);
                    Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
                m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => add(hwnd),
                _ => return DefWindowProcW(hwnd, message, wparam, lparam),
            }
            0
        }
    }

    pub fn run(tx: mpsc::UnboundedSender<Msg>, ctx: egui::Context) {
        let _ = LINK.set((tx, ctx));
        // SAFETY: plain Win32 calls on this thread, which owns the window and its queue.
        unsafe {
            let class = wide("Cr1TiFyTray");
            let instance = GetModuleHandleW(null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(proc);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            // The system tells when the task bar was made again, for example after the
            // explorer restarted, and the icon has to be put back then.
            TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
            let window = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), instance, null());
            if window.is_null() {
                return;
            }
            WINDOW.store(window as isize, Ordering::Release);
            add(window);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, HWND_MESSAGE, SendMessageW, WM_APP, WM_LBUTTONUP};

    use super::*;

    /// Puts a real icon into the notification area and clicks it by message, not by mouse.
    /// Ignored by default because it touches the shell of the desktop it runs on.
    #[test]
    #[ignore]
    fn the_icon_is_added_and_a_click_asks_for_the_window() {
        let (tx, _rx) = mpsc::unbounded_channel();
        start(tx, egui::Context::default());
        let until = Instant::now() + Duration::from_secs(5);
        while !win::ADDED.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(win::ADDED.load(Ordering::Acquire), "the shell took the icon");
        let class: Vec<u16> = "Cr1TiFyTray ".encode_utf16().collect();
        // SAFETY: looks a window up and sends it one message.
        let window = unsafe { FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), class.as_ptr(), std::ptr::null()) };
        assert!(!window.is_null());
        let _ = take();
        unsafe { SendMessageW(window, WM_APP + 1, 1, WM_LBUTTONUP as isize) };
        assert_eq!(take(), vec![Cmd::Show]);
        set_tooltip("Song - Artist");
        remove();
    }
}
