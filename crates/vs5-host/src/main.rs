#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut shm = None;
    let mut config = None;
    let mut external = None;
    let mut game = None;
    let mut name = None;
    let mut host_hwnd: usize = 0;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--shm" => shm = args.next(),
            "--config" => config = args.next().map(PathBuf::from),
            "--external" => external = args.next().map(PathBuf::from),
            "--game" => game = args.next().map(PathBuf::from),
            "--name" => name = args.next(),
            "--host-hwnd" => host_hwnd = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0),
            _ => {}
        }
    }

    let Some(shm) = shm else {
        std::process::exit(2);
    };

    #[cfg(windows)]
    {
        if let (Some(ext), Some(game)) = (external, game) {
            let core_name = name.unwrap_or_else(|| "External".into());
            if vs5_retro::ipc::run_external_host_process(&shm, &ext, &game, &core_name, host_hwnd).is_err() {
                std::process::exit(1);
            }
            return;
        }
        let Some(config) = config else {
            std::process::exit(2);
        };
        if vs5_retro::ipc::run_host_process(&shm, &config).is_err() {
            std::process::exit(1);
        }
    }
}
