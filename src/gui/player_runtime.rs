//! A private copy of the WebView2 runtime that carries the app's name and icon.
//!
//! The Windows volume mixer takes an app's name and icon from the program file that plays
//! the sound, not from the audio session. The sound of the built-in player comes from
//! `msedgewebview2.exe`, so the mixer lists it as "Microsoft Edge WebView2". WebView2 can
//! run from any folder that looks like its runtime (`WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`),
//! so this builds such a folder next to the app's data. The big files of the installed
//! runtime are only linked (it is 770 MB), `msedgewebview2.exe` is a real copy whose
//! version info and icon are replaced by the ones of this app.
//!
//! When anything fails (no runtime found, symbolic links not allowed) the player simply
//! uses the installed runtime and shows up as "Microsoft Edge WebView2".

use std::path::PathBuf;

/// Folder of the renamed runtime, built on first use. `None` means: use the installed one.
pub fn prepare() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        win::prepare()
    }
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
mod win {
    use std::{
        fs, io,
        path::{Path, PathBuf},
    };

    use windows::{
        Win32::{
            Foundation::{FreeLibrary, HMODULE},
            System::LibraryLoader::{
                BeginUpdateResourceW, EndUpdateResourceW, EnumResourceLanguagesW, EnumResourceNamesW, FindResourceExW,
                GetModuleHandleW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW, LoadResource, LockResource,
                SizeofResource, UpdateResourceW,
            },
        },
        core::{BOOL, HSTRING, PCWSTR},
    };

    const EXE: &str = "msedgewebview2.exe";
    const MARKER: &str = ".named";
    /// Files below this size are copied instead of linked.
    const SMALL_FILE: u64 = 1 << 20;
    /// RT_ICON, RT_GROUP_ICON and RT_VERSION: what the mixer and the task manager show.
    const TYPES: [u16; 3] = [3, 14, 16];

    pub fn prepare() -> Option<PathBuf> {
        let source = installed_runtime()?;
        let version = source.file_name()?.to_owned();
        let root = dirs::data_local_dir()?.join("cr1tify").join("webview2");
        let dest = root.join(&version);
        if !dest.join(MARKER).exists() {
            let _ = fs::remove_dir_all(&dest);
            if let Err(e) = build(&source, &dest) {
                eprintln!("[player] could not build the renamed web view runtime: {e}");
                let _ = fs::remove_dir_all(&dest);
                return None;
            }
        }
        // Older runtime versions are not needed anymore.
        for old in fs::read_dir(&root).into_iter().flatten().flatten() {
            if old.file_name() != version {
                let _ = fs::remove_dir_all(old.path());
            }
        }
        Some(dest)
    }

    /// The newest installed WebView2 runtime folder (the one that holds `msedgewebview2.exe`).
    fn installed_runtime() -> Option<PathBuf> {
        ["ProgramFiles(x86)", "ProgramFiles"]
            .into_iter()
            .filter_map(std::env::var_os)
            .flat_map(|base| {
                let apps = PathBuf::from(base).join("Microsoft").join("EdgeWebView").join("Application");
                fs::read_dir(apps).into_iter().flatten().flatten().map(|e| e.path())
            })
            .filter(|dir| dir.join(EXE).is_file())
            .filter_map(|dir| {
                let key: Vec<u32> = dir.file_name()?.to_str()?.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
                Some((key, dir))
            })
            .max()
            .map(|(_, dir)| dir)
    }

    fn build(source: &Path, dest: &Path) -> io::Result<()> {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        fs::create_dir_all(dest)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let name = entry.file_name();
            let target = dest.join(&name);
            if entry.file_type()?.is_dir() {
                symlink_dir(entry.path(), target)?;
            } else if name == EXE || entry.metadata()?.len() < SMALL_FILE {
                // Small files are copied: the side by side manifest of the exe must be a real file.
                fs::copy(entry.path(), &target)?;
            } else {
                symlink_file(entry.path(), target)?;
            }
        }
        copy_resources(&dest.join(EXE)).map_err(io::Error::other)?;
        fs::write(dest.join(MARKER), "")
    }

    /// A resource name: a number or a text.
    #[derive(Clone)]
    enum Name {
        Id(usize),
        Text(Vec<u16>),
    }

    impl Name {
        fn from_ptr(p: PCWSTR) -> Self {
            let raw = p.0 as usize;
            if raw <= 0xFFFF {
                return Name::Id(raw);
            }
            // SAFETY: Windows passes a nul-terminated string when the name is not a number.
            let mut text: Vec<u16> = unsafe { p.as_wide() }.to_vec();
            text.push(0);
            Name::Text(text)
        }

        fn ptr(&self) -> PCWSTR {
            match self {
                Name::Id(id) => PCWSTR(*id as *const u16),
                Name::Text(text) => PCWSTR(text.as_ptr()),
            }
        }
    }

    unsafe extern "system" fn on_name(_: HMODULE, _: PCWSTR, name: PCWSTR, param: isize) -> BOOL {
        // SAFETY: `param` is the `Vec` handed to `EnumResourceNamesW` below.
        unsafe { &mut *(param as *mut Vec<Name>) }.push(Name::from_ptr(name));
        BOOL(1)
    }

    unsafe extern "system" fn on_language(_: HMODULE, _: PCWSTR, _: PCWSTR, language: u16, param: isize) -> BOOL {
        // SAFETY: `param` is the `Vec` handed to `EnumResourceLanguagesW` below.
        unsafe { &mut *(param as *mut Vec<u16>) }.push(language);
        BOOL(1)
    }

    /// Every (type, name, language) of the icon and version resources of a module.
    fn entries(module: HMODULE) -> Vec<(u16, Name, u16)> {
        let mut found = Vec::new();
        for ty in TYPES {
            let mut names: Vec<Name> = Vec::new();
            // SAFETY: the callback only pushes onto the `Vec` that outlives the call.
            let _ = unsafe { EnumResourceNamesW(Some(module), PCWSTR(ty as usize as *const u16), Some(on_name), &mut names as *mut _ as isize) };
            for name in names {
                let mut languages: Vec<u16> = Vec::new();
                // SAFETY: as above.
                let _ = unsafe {
                    EnumResourceLanguagesW(Some(module), PCWSTR(ty as usize as *const u16), name.ptr(), Some(on_language), &mut languages as *mut _ as isize)
                };
                found.extend(languages.into_iter().map(|l| (ty, name.clone(), l)));
            }
        }
        found
    }

    /// Replaces the icon and version info of `exe` with those of the running app.
    fn copy_resources(exe: &Path) -> Result<(), String> {
        let ty = |t: u16| PCWSTR(t as usize as *const u16);
        unsafe {
            let own = GetModuleHandleW(PCWSTR::null()).map_err(|e| e.to_string())?;
            let wanted = entries(own);
            if wanted.is_empty() {
                return Err("the app has no icon resources".into());
            }
            let path = HSTRING::from(exe.as_os_str());
            let image = LoadLibraryExW(&path, None, LOAD_LIBRARY_AS_DATAFILE).map_err(|e| e.to_string())?;
            let old = entries(image);
            let _ = FreeLibrary(image);

            let update = BeginUpdateResourceW(&path, false).map_err(|e| e.to_string())?;
            let mut result = Ok(());
            for (t, name, lang) in &old {
                // No data deletes the resource.
                if let Err(e) = UpdateResourceW(update, ty(*t), name.ptr(), *lang, None, 0) {
                    result = Err(e.to_string());
                }
            }
            for (t, name, lang) in &wanted {
                let Ok(found) = Ok::<_, ()>(FindResourceExW(Some(own), ty(*t), name.ptr(), *lang)) else { continue };
                if found.is_invalid() {
                    continue;
                }
                let size = SizeofResource(Some(own), found);
                let Ok(loaded) = LoadResource(Some(own), found) else { continue };
                let data = LockResource(loaded);
                if let Err(e) = UpdateResourceW(update, ty(*t), name.ptr(), *lang, Some(data), size) {
                    result = Err(e.to_string());
                }
            }
            // Discard everything when a step failed, the file stays untouched.
            let _ = EndUpdateResourceW(update, result.is_err());
            result
        }
    }
}
