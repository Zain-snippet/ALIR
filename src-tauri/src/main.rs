#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod chat_store;
#[cfg(windows)]
mod diagnostics;
#[cfg(windows)]
mod file_content;
#[cfg(windows)]
mod image_ocr;
#[cfg(windows)]
mod inference;
#[cfg(windows)]
mod model_files;
#[cfg(windows)]
mod model_import;
#[cfg(windows)]
mod native_files;
#[cfg(windows)]
mod projects;
#[cfg(windows)]
mod resources;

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
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder
        .setup(diagnostics::setup)
        .invoke_handler(tauri::generate_handler![
            probe_worker,
            diagnostics::hardware_report,
            diagnostics::telemetry_history,
            diagnostics::export_diagnostics,
            chat_store::list_local_chats,
            chat_store::open_local_chat,
            chat_store::save_local_chat,
            chat_store::delete_local_chat,
            image_ocr::read_image_text,
            file_content::read_document,
            projects::open_project,
            projects::list_project_files,
            projects::read_project_file,
            projects::save_project_file,
            projects::save_text_as,
            resources::resource_permissions,
            resources::apply_resource_permissions,
            inference::model_library,
            inference::runtime_status,
            inference::runtime_preferences,
            inference::load_local_model,
            inference::unload_local_model,
            inference::stop_generation,
            inference::generate_chat,
            inference::benchmark_model,
            model_files::download_catalog_model,
            model_files::remove_catalog_model,
            model_import::import_local_model,
            model_import::forget_local_model,
        ]);
    #[cfg(not(windows))]
    let builder = builder.invoke_handler(tauri::generate_handler![probe_worker]);

    if let Err(error) = builder.run(tauri::generate_context!()) {
        eprintln!("ALIR could not start: {error}");
        std::process::exit(1);
    }
}
