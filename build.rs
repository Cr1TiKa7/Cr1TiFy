//! Windows only: puts the app icon into the executables.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Cr1TiFy");
        res.set("FileDescription", "Cr1TiFy, a Spotify client");
        if let Err(e) = res.compile() {
            // A missing resource compiler must not break the build, the icon is cosmetic.
            println!("cargo:warning=could not embed the icon: {e}");
        }
    }
}
