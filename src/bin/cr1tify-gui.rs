//! Opens the Cr1TiFy window. The first start asks to log in with Spotify; after that the
//! saved login is used (log out in the settings).
//!
//! Usage: `cr1tify-gui [--theme NAME|FILE.css] [--no-player]`

// In release builds the window has no console. `attach_console` gives `--help` and errors a
// terminal again when the app is started from one.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    attach_console();
    let mut theme = None;
    let mut player = true;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--theme" | "-t" => match args.next() {
                Some(value) => theme = Some(value),
                None => return fail(&"--theme needs a theme name or a .css file"),
            },
            "--no-player" => player = false,
            "--help" | "-h" => {
                println!("Usage: cr1tify-gui [--theme NAME|FILE.css] [--no-player]");
                println!("The built-in player (needs Spotify Premium) plays the audio itself; --no-player");
                println!("only remote controls another Spotify device.");
                println!("Built-in themes: spotify-dark, spotify, glass, daylight, synthwave, spotube-dark, spotube-light. Own themes go to the");
                println!("themes folder inside the cr1tify config directory.");
                return;
            }
            other => return fail(&format!("unknown argument `{other}`")),
        }
    }

    // The API calls run on this runtime while the window runs on the main thread.
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => return fail(&e),
    };
    let _guard = runtime.enter();
    // Nobody logged in yet (or logged out): the window starts with the login screen.
    let client = cr1tify::Client::from_default_store().ok();
    if let Err(e) = cr1tify::gui::run(client, theme.as_deref(), player) {
        fail(&e);
    }
}

fn fail(e: &dyn std::fmt::Display) {
    eprintln!("error: {e}");
    show_error(&e.to_string());
    std::process::exit(1);
}

/// Connects to the console of the parent process, if there is one.
#[cfg(windows)]
fn attach_console() {
    // SAFETY: plain Win32 call without pointers; failing (no parent console) is fine.
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_console() {}

/// A window has no console in release builds, so a startup error would go unnoticed.
#[cfg(all(windows, not(debug_assertions)))]
fn show_error(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("Cr1TiFy"));
    // SAFETY: both buffers are NUL terminated and outlive the call.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(all(windows, not(debug_assertions))))]
fn show_error(_text: &str) {}
