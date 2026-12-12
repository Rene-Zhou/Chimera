#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = chimera_app::run() {
        eprintln!("Chimera: {error:#}");
        std::process::exit(1);
    }
}
