use crate::resources::ResourceState;
use alir_runtime::hardware::{HardwareCapabilityReport, Telemetry, TelemetrySample};
use std::{
    error::Error,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tauri::{App, Manager, State};

pub struct Diagnostics {
    data_dir: PathBuf,
    telemetry: Arc<Mutex<Telemetry>>,
}

pub fn setup(app: &mut App) -> Result<(), Box<dyn Error>> {
    let data_dir = app.path().app_local_data_dir()?;
    std::fs::create_dir_all(&data_dir)?;
    app.manage(ResourceState::open(&data_dir));
    let mut telemetry = Telemetry::default();
    telemetry.sample();
    let telemetry = Arc::new(Mutex::new(telemetry));
    let sampler = Arc::downgrade(&telemetry);
    thread::Builder::new()
        .name("alir-telemetry".into())
        .spawn(move || {
            loop {
                thread::sleep(Duration::from_secs(1));
                let Some(telemetry) = sampler.upgrade() else {
                    break;
                };
                let Ok(mut telemetry) = telemetry.lock() else {
                    break;
                };
                telemetry.sample();
            }
        })?;
    app.manage(Diagnostics {
        data_dir,
        telemetry,
    });
    Ok(())
}

#[tauri::command]
pub async fn hardware_report(
    state: State<'_, Diagnostics>,
) -> Result<HardwareCapabilityReport, String> {
    let data_dir = state.data_dir.clone();
    let sample = telemetry_history(state)?
        .pop()
        .ok_or("No telemetry sample is available")?;
    tauri::async_runtime::spawn_blocking(move || HardwareCapabilityReport::scan(&data_dir, sample))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn telemetry_history(state: State<'_, Diagnostics>) -> Result<Vec<TelemetrySample>, String> {
    let telemetry = state
        .telemetry
        .lock()
        .map_err(|_| "Telemetry state is unavailable".to_string())?;
    Ok(telemetry.history())
}
