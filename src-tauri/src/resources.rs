use alir_runtime::{
    hardware::HardwareCapabilityReport,
    resources::{GpuPermission, ResourcePermissions},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::State;

use crate::diagnostics::{Diagnostics, hardware_report};

const SCHEMA_VERSION: u32 = 1;
const MAX_PREFERENCES_BYTES: u64 = 64 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    version: u32,
    resources: ResourcePermissions,
}

pub struct ResourceState {
    path: PathBuf,
    permissions: Arc<Mutex<ResourcePermissions>>,
    load_error: Option<String>,
}

impl ResourceState {
    pub fn open(data_dir: &Path) -> Self {
        let path = data_dir.join("resources.json");
        let (permissions, load_error) = match read_preferences(&path) {
            Ok(permissions) => (permissions, None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                (ResourcePermissions::default(), None)
            }
            Err(error) => (ResourcePermissions::default(), Some(error.to_string())),
        };
        Self {
            path,
            permissions: Arc::new(Mutex::new(permissions)),
            load_error,
        }
    }

    pub fn shared_permissions(&self) -> Arc<Mutex<ResourcePermissions>> {
        self.permissions.clone()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceView {
    permissions: ResourcePermissions,
    load_error: Option<String>,
}

#[tauri::command]
pub fn resource_permissions(resources: State<'_, ResourceState>) -> Result<ResourceView, String> {
    let permissions = resources
        .permissions
        .lock()
        .map_err(|_| "Resource state is unavailable")?;
    Ok(ResourceView {
        permissions: permissions.clone(),
        load_error: resources.load_error.clone(),
    })
}

#[tauri::command]
pub async fn apply_resource_permissions(
    resources: State<'_, ResourceState>,
    hardware: State<'_, Diagnostics>,
    inference: State<'_, crate::inference::Inference>,
    permissions: ResourcePermissions,
) -> Result<ResourceView, String> {
    let report = hardware_report(hardware).await?;
    let settings = validate(permissions, &report)?;
    let mut session = inference.lock_session()?;
    let mut current = resources
        .permissions
        .lock()
        .map_err(|_| "Resource state is unavailable")?;
    if let Some(error) = &resources.load_error {
        return Err(format!(
            "Could not read saved resource settings. Resolve resources.json before replacing it: {error}"
        ));
    }
    write_preferences(&resources.path, &settings).map_err(|error| error.to_string())?;
    if *current != settings {
        inference.clear_for_policy_change(&mut session)?;
    }
    *current = settings.clone();
    Ok(ResourceView {
        permissions: settings,
        load_error: None,
    })
}

fn validate(
    permissions: ResourcePermissions,
    report: &HardwareCapabilityReport,
) -> Result<ResourcePermissions, String> {
    let total_ram = report
        .telemetry
        .memory
        .value
        .as_ref()
        .map(|memory| memory.total_bytes);
    let threads = report.logical_processors.unwrap_or(0);
    if permissions.cpu.max_threads == 0
        || (permissions.cpu.allowed && permissions.cpu.max_threads > threads)
    {
        return Err("Choose a thread limit within the detected processor count.".into());
    }
    let ram_mib = u64::from(permissions.ram.budget_mib) + u64::from(permissions.ram.reserve_mib);
    if permissions.ram.allowed
        && (permissions.ram.budget_mib == 0
            || !total_ram.is_some_and(|bytes| ram_mib <= bytes / (1024 * 1024)))
    {
        return Err("The RAM budget and reserve must fit in detected physical memory.".into());
    }
    let mut seen = BTreeSet::new();
    for gpu in &permissions.gpus {
        if !seen.insert(&gpu.adapter_id) {
            return Err("GPU settings contain a duplicate adapter.".into());
        }
        if gpu
            .compute_percent
            .is_some_and(|percent| percent == 0 || percent > 100)
        {
            return Err("The GPU compute target must be between 1 and 100 percent.".into());
        }
        validate_adapter(gpu, report)?;
    }
    Ok(permissions)
}

fn validate_adapter(
    permission: &GpuPermission,
    report: &HardwareCapabilityReport,
) -> Result<(), String> {
    let adapter = report
        .adapters
        .as_ref()
        .and_then(|adapters| {
            adapters
                .iter()
                .find(|adapter| adapter.id == permission.adapter_id)
        })
        .ok_or("A GPU setting refers to an adapter that is no longer visible. Rescan hardware.")?;
    if permission.allowed && (adapter.software || permission.budget_mib == 0) {
        return Err(format!(
            "Choose a nonzero budget for a hardware adapter ({})",
            adapter.name
        ));
    }
    let maximum = adapter.dedicated_bytes.max(adapter.shared_bytes);
    if permission.allowed && u64::from(permission.budget_mib) > maximum / (1024 * 1024) {
        return Err(format!(
            "The GPU budget exceeds reported memory ({})",
            adapter.name
        ));
    }
    Ok(())
}

fn read_preferences(path: &Path) -> io::Result<ResourcePermissions> {
    let mut buffer = Vec::new();
    File::open(path)?
        .take(MAX_PREFERENCES_BYTES + 1)
        .read_to_end(&mut buffer)?;
    if buffer.len() as u64 > MAX_PREFERENCES_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Resource settings exceed their size limit",
        ));
    }
    let mut loaded: Preferences = serde_json::from_slice(&buffer).map_err(io::Error::other)?;
    if loaded.version != SCHEMA_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Unknown resource settings version",
        ));
    }
    // DXGI LUIDs identify adapters within a session. Require fresh GPU permission after restart.
    loaded.resources.gpus.clear();
    Ok(loaded.resources)
}

fn write_preferences(path: &Path, settings: &ResourcePermissions) -> io::Result<()> {
    let mut resources = settings.clone();
    resources.gpus.clear();
    let data = serde_json::to_vec_pretty(&Preferences {
        version: SCHEMA_VERSION,
        resources,
    })
    .map_err(io::Error::other)?;
    write_atomic(path, &data)
}

pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    let temporary = path.with_extension(format!("{:016x}.tmp", u64::from_le_bytes(random)));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_cpu_and_ram_while_discarding_session_gpu_choices() {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).unwrap();
        let directory = std::env::temp_dir().join(format!(
            "alir-permissions-test-{:016x}",
            u64::from_le_bytes(random)
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("resources.json");
        let mut permissions = ResourcePermissions::default();
        permissions.cpu.allowed = true;
        permissions.ram.allowed = true;
        permissions.gpus.push(GpuPermission {
            adapter_id: "current-session-adapter".to_string(),
            allowed: true,
            budget_mib: 128,
            compute_percent: None,
        });
        write_preferences(&path, &permissions).unwrap();
        permissions.ram.budget_mib = 2048;
        write_preferences(&path, &permissions).unwrap();
        let saved = read_preferences(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
        assert_eq!(saved.cpu, permissions.cpu);
        assert_eq!(saved.ram, permissions.ram);
        assert!(saved.gpus.is_empty());
    }
}
