//! A notice of Windows ("toast") for new releases, so that it shows up even while the
//! window is minimized. Windows only shows toasts of an app it knows by name: the name is
//! registered for the current user in the registry the first time.

/// Shows a toast. Runs on its own thread, the answer of Windows is not waited for.
pub(super) fn show(title: String, body: String) {
    #[cfg(windows)]
    {
        std::thread::spawn(move || {
            if let Err(e) = windows_toast::show(&title, &body)
                && std::env::var_os("CR1TIFY_DEBUG").is_some()
            {
                eprintln!("toast: {e}");
            }
        });
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body);
    }
}

/// The text of a toast has to be valid XML.
#[cfg_attr(not(windows), allow(dead_code))]
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

#[cfg(windows)]
mod windows_toast {
    use windows::{
        Data::Xml::Dom::XmlDocument,
        UI::Notifications::{ToastNotification, ToastNotificationManager},
        Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
        core::HSTRING,
    };

    /// The name the toasts come from.
    const AUMID: &str = "Cr1TiFy";

    /// Tells Windows the display name of [`AUMID`]. Without it the toast is dropped.
    fn register() {
        use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegSetValueExW};
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let key = wide(&format!(r"Software\Classes\AppUserModelId\{AUMID}"));
        let name = wide("DisplayName");
        let value = wide("Cr1TiFy");
        let mut handle: HKEY = std::ptr::null_mut();
        // SAFETY: all pointers are valid for the call, the strings end with a zero, and
        // the key that was opened is closed again.
        unsafe {
            if RegCreateKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, std::ptr::null(), &mut handle, std::ptr::null_mut()) == 0 {
                RegSetValueExW(handle, name.as_ptr(), 0, REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32);
                RegCloseKey(handle);
            }
        }
    }

    pub(super) fn show(title: &str, body: &str) -> windows::core::Result<()> {
        // SAFETY: plain COM initialization of this thread, which only lives for this call.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        register();
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
            super::escape(title),
            super::escape(body)
        )))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
    }

    #[cfg(test)]
    mod tests {
        /// Shows a real toast: run it by hand with `cargo test --features gui toast -- --ignored`.
        #[test]
        #[ignore]
        fn a_toast_shows_up() {
            super::show("Cr1TiFy test", "A toast & its <text>").unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_text_is_made_safe_for_xml() {
        assert_eq!(super::escape("A & B <c> \"d\" 'e'"), "A &amp; B &lt;c&gt; &quot;d&quot; &apos;e&apos;");
    }
}
