//! Names the audio of the built-in player after the app.
//!
//! The sound comes from WebView2 helper processes, so the Windows volume mixer would list
//! it as "Microsoft Edge WebView2". Any process may set the display name and icon of an
//! audio session, so a small thread renames the sessions of our own child processes.

/// Keeps the audio sessions of this process tree named `name`. Does nothing off Windows.
pub fn keep_named(name: &'static str) {
    #[cfg(windows)]
    {
        std::thread::spawn(move || {
            loop {
                let _ = win::rename_sessions(name);
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        });
    }
    #[cfg(not(windows))]
    let _ = name;
}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;

    use windows::{
        Win32::{
            Foundation::CloseHandle,
            Media::Audio::{
                DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
                MMDeviceEnumerator, eRender,
            },
            System::{
                Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree},
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
                },
            },
        },
        core::{GUID, Interface, PCWSTR},
    };

    /// Parent of every running process.
    fn parents() -> HashMap<u32, u32> {
        let mut map = HashMap::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return map };
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snap, &mut entry).is_ok();
            while more {
                map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
                more = Process32NextW(snap, &mut entry).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        map
    }

    /// Whether `pid` is this process or one of its descendants.
    fn ours(parents: &HashMap<u32, u32>, mut pid: u32) -> bool {
        let me = std::process::id();
        for _ in 0..16 {
            if pid == me {
                return true;
            }
            match parents.get(&pid) {
                Some(&parent) if parent != pid => pid = parent,
                _ => return false,
            }
        }
        false
    }

    pub fn rename_sessions(name: &str) -> windows::core::Result<()> {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let icon: Vec<u16> = std::env::current_exe()
            .map(|p| format!("{},0", p.display()))
            .unwrap_or_default()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let parents = parents();
        unsafe {
            // Ok if COM is already set up on this thread.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for d in 0..devices.GetCount()? {
                let manager: IAudioSessionManager2 = devices.Item(d)?.Activate(CLSCTX_ALL, None)?;
                let sessions = manager.GetSessionEnumerator()?;
                for s in 0..sessions.GetCount()? {
                    let control = sessions.GetSession(s)?;
                    let Ok(control2) = control.cast::<IAudioSessionControl2>() else { continue };
                    if !control2.GetProcessId().is_ok_and(|pid| pid != 0 && ours(&parents, pid)) {
                        continue;
                    }
                    let current = control.GetDisplayName()?;
                    let named = current.to_string().is_ok_and(|c| c == name);
                    CoTaskMemFree(Some(current.0 as *const _));
                    if !named {
                        let none = GUID::zeroed();
                        control.SetDisplayName(PCWSTR(wide.as_ptr()), &none)?;
                        if icon.len() > 1 {
                            control.SetIconPath(PCWSTR(icon.as_ptr()), &none)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
