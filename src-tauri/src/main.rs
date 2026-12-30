#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[tauri::command]
async fn probe_worker() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        {
            let executable = std::env::current_exe().map_err(|e| e.to_string())?;
            let worker = executable.with_file_name("alir-worker.exe");
            alir_runtime::transport::probe_worker(&worker).map_err(|e| e.to_string())
        }
        #[cfg(not(windows))]
        Err("ALIR requires Windows x64".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn main() {
    if let Err(error) = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![probe_worker])
        .run(tauri::generate_context!())
    {
        eprintln!("ALIR could not start: {error}");
        std::process::exit(1);
    }
}
