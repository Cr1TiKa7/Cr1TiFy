//! Opens the Cr1TiFy window. Log in first with `cr1tify login`.
//!
//! Usage: `cr1tify-gui [--theme NAME|FILE.css] [--no-player]`

fn main() {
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
                println!("Built-in themes: spotify-dark, daylight, synthwave. Own themes go to the");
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
    let result = cr1tify::Client::from_default_store().and_then(|c| cr1tify::gui::run(c, theme.as_deref(), player));
    if let Err(e) = result {
        fail(&e);
    }
}

fn fail(e: &dyn std::fmt::Display) {
    eprintln!("error: {e}");
    std::process::exit(1);
}
