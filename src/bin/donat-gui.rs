// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    // `donat-gui login <platform> [start_url]`: the login window the GUI starts as a child process,
    // so logging in works even when only donat-gui was built.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("login") {
        let r = match args.get(2).and_then(|p| donat::platform::Platform::from_id(p)) {
            Some(p) => donat::cookies::login_here(p, args.get(3).map(String::as_str)),
            None => Err(anyhow::anyhow!("unknown platform")),
        };
        if let Err(e) = &r {
            // The GUI shows this to the user.
            eprintln!("{e:#}");
        }
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    donat::gui::run()
}
