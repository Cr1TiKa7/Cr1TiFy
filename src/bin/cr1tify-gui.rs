//! Opens the Cr1TiFy window. Log in first with `cr1tify login`.

fn main() {
    // The API calls run on this runtime while the window runs on the main thread.
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => return fail(&e),
    };
    let _guard = runtime.enter();
    let result = cr1tify::Client::from_default_store().and_then(cr1tify::gui::run);
    if let Err(e) = result {
        fail(&e);
    }
}

fn fail(e: &dyn std::fmt::Display) {
    eprintln!("error: {e}");
    std::process::exit(1);
}
