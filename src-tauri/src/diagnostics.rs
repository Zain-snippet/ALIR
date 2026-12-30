use crate::inference::Inference;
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
    app.manage(crate::projects::ProjectState::default());
    let inference = Inference::open(&data_dir);
    app.manage(inference.clone());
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
                let sample = telemetry.sample();
                drop(telemetry);
                inference.observe(&sample);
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

#[tauri::command]
pub async fn export_diagnostics(
    state: State<'_, Diagnostics>,
    consent: bool,
) -> Result<String, String> {
    if !consent {
        return Err("Confirm the local diagnostic export".into());
    }
    let directory = state.data_dir.clone();
    let report = hardware_report(state).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let adapters = report.adapters.map(|adapters| {
            adapters.into_iter().map(|adapter| {
            serde_json::json!({
                "name": adapter.name, "vendorId": adapter.vendor_id,
                "dedicatedBytes": adapter.dedicated_bytes, "sharedBytes": adapter.shared_bytes,
                "temperatureConfidence": adapter.temperature_c.confidence,
            })
        }).collect::<Vec<_>>()
        });
        let json = serde_json::to_vec_pretty(&serde_json::json!({
            "schema": 1, "os": report.os, "architecture": report.architecture,
            "cpu": report.cpu, "logicalProcessors": report.logical_processors,
            "cpuTemperatureConfidence": report.telemetry.cpu_temperature_c.confidence,
            "memory": report.telemetry.memory, "adapters": adapters,
        }))
        .map_err(|error| error.to_string())?;
        let output = directory.join("diagnostics.json");
        crate::resources::write_atomic(&output, &json).map_err(|error| error.to_string())?;
        Ok(output.to_string_lossy().into_owned())
    })
    .await
    .map_err(|error| error.to_string())?
}
