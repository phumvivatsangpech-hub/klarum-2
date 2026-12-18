#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut shot = None;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--screenshot" {
            shot = args.get(i + 1).map(PathBuf::from);
            i += 1;
        }
        i += 1;
    }
    #[cfg(not(target_os = "android"))]
    if let Err(e) = wavecraft::run_desktop(shot) {
        eprintln!("WaveCraft could not start: {e}");
    }
    #[cfg(target_os = "android")]
    let _ = shot;
}
