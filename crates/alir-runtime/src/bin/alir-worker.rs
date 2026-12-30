#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [name, pid] => pid
            .parse()
            .map_err(std::io::Error::other)
            .and_then(|pid| alir_runtime::transport::run_worker(name, pid)),
        _ => Err(std::io::Error::other(
            "expected pipe name and server process ID",
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ALIR worker: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("ALIR worker requires Windows x64");
    std::process::ExitCode::FAILURE
}
