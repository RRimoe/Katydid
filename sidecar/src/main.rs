mod downloader;
mod dub;
mod hardware;
mod manifest;
mod net;
mod server;
mod stt;
mod tts;
mod vad;
mod worker;

use crate::server::AppState;
use std::env;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn default_data_dir() -> PathBuf {
    if let Ok(custom) = env::var("KATYDID_DATA_DIR") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            return PathBuf::from(appdata).join("Katydid").join("sidecar");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Katydid")
                .join("sidecar");
        }
    }
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("katydid").join("sidecar");
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home).join(".local").join("share").join("katydid").join("sidecar");
    }
    env::temp_dir().join("katydid-sidecar")
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) == Some(tts::WORKER_ARG) {
        std::process::exit(tts::run_worker(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some(stt::WORKER_ARG) {
        std::process::exit(stt::run_worker(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some(dub::speakers::WORKER_ARG) {
        std::process::exit(dub::speakers::run_worker(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some(dub::timbre::WORKER_ARG) {
        std::process::exit(dub::timbre::run_worker(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some(dub::listener::WORKER_ARG) {
        std::process::exit(dub::listener::run_worker(&args[2..]));
    }
    let mut port: Option<u16> = env::var("KATYDID_SIDECAR_PORT").ok().and_then(|v| v.parse().ok());
    let mut data_dir = default_data_dir();
    let mut allow_remote = true;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--port" if i + 1 < args.len() => {
                port = args[i + 1].parse().ok();
                i += 2;
            }
            "--data-dir" if i + 1 < args.len() => {
                data_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--offline" => {
                allow_remote = false;
                i += 1;
            }
            _ => i += 1,
        }
    }

    let state = AppState::new(data_dir, allow_remote);
    let listen_port = port.unwrap_or(state.manifest.defaults.port);
    let idle_secs = state.manifest.defaults.idle_unload_seconds;

    state.workers.lock().unwrap().drop_replaced_engine(&state.manifest);
    if allow_remote {
        server::start_engine_update(Arc::clone(&state));
    }

    let watchdog_state = Arc::clone(&state);
    thread::spawn(move || {
        while !watchdog_state.shutdown.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(15));
            let mut workers = watchdog_state.workers.lock().unwrap();
            if watchdog_state.chats.load(Ordering::SeqCst) > 0 {
                workers.touch();
                continue;
            }
            if workers.loaded_profile.is_some()
                && workers.last_activity.elapsed() >= Duration::from_secs(idle_secs)
            {
                eprintln!("katydid-sidecar: idle timeout reached, releasing RAM/VRAM");
                workers.unload();
            }
        }
    });

    if let Err(e) = server::run_server(listen_port, state) {
        eprintln!("katydid-sidecar fatal: {e}");
        std::process::exit(1);
    }
}
