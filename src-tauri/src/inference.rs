use crate::{
    diagnostics::{Diagnostics, hardware_report},
    resources::ResourceState,
};
use alir_runtime::{
    catalog::{self, ModelEntry},
    chat::{Generate, GenerationStats, Message, Role},
    hardware::{HardwareCapabilityReport, TelemetrySample},
    protocol::{Load, Placement},
    resources::ResourcePermissions,
    transport::{Session, SessionError},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{State, ipc::Channel};

const MIB: u64 = 1024 * 1024;
const LOG_LIMIT: usize = 32;

#[derive(Copy, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Eco,
    #[default]
    Balanced,
    Performance,
}

#[derive(Copy, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Safety {
    #[default]
    Normal,
    Throttled,
    Stopped,
    Recovering,
}

#[derive(Copy, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Generating,
    Stopped,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    timestamp_ms: u64,
    safety: Safety,
    reason: &'static str,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeView {
    worker: WorkerStatus,
    safety: Safety,
    profile: Profile,
    effective_profile: Profile,
    device: Option<Placement>,
    context: Option<usize>,
    memory_limit_mib: Option<u64>,
    load_ms: Option<u64>,
    benchmark: Option<GenerationStats>,
    action_log: VecDeque<Action>,
    offline: bool,
}

#[derive(Default)]
struct Pressure {
    low: u8,
    healthy: u8,
    reserve_bytes: u64,
}

pub struct Core {
    session: Mutex<Option<Session>>,
    view: Mutex<RuntimeView>,
    pressure: Mutex<Pressure>,
    cancel: AtomicBool,
    protective_stop: AtomicBool,
    pub(crate) offline: AtomicBool,
    pub(crate) download: Mutex<()>,
    pub(crate) data_dir: PathBuf,
}

#[derive(Clone)]
pub struct Inference(pub(crate) Arc<Core>);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    profile: Profile,
    offline: bool,
}

impl Inference {
    pub fn open(data_dir: &Path) -> Self {
        let preferences = fs::read(data_dir.join("runtime.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Preferences>(&bytes).ok());
        let profile = preferences
            .as_ref()
            .map(|prefs| prefs.profile)
            .unwrap_or_default();
        let offline = preferences.is_none_or(|prefs| prefs.offline);
        Self(Arc::new(Core {
            session: Mutex::new(None),
            view: Mutex::new(RuntimeView {
                profile,
                effective_profile: Profile::Eco,
                offline,
                ..Default::default()
            }),
            pressure: Mutex::new(Pressure::default()),
            cancel: AtomicBool::new(false),
            protective_stop: AtomicBool::new(false),
            offline: AtomicBool::new(offline),
            download: Mutex::new(()),
            data_dir: data_dir.to_path_buf(),
        }))
    }

    pub fn lock_session(&self) -> Result<MutexGuard<'_, Option<Session>>, String> {
        self.0.session.try_lock().map_err(|_| {
            "The model worker is busy. Stop generation or wait for loading to finish.".to_string()
        })
    }

    pub fn clear_for_policy_change(&self, session: &mut Option<Session>) -> Result<(), String> {
        let mut state = self
            .0
            .view
            .lock()
            .map_err(|_| "Runtime status unavailable")?;
        *session = None;
        clear_model(&mut state, WorkerStatus::Idle);
        Ok(())
    }

    pub fn observe(&self, sample: &TelemetrySample) {
        let Some(memory) = sample.memory.value.as_ref() else {
            return;
        };
        let Ok(mut pressure) = self.0.pressure.lock() else {
            return;
        };
        if pressure.reserve_bytes == 0 {
            return;
        }
        let reserve = pressure.reserve_bytes;
        let low = memory.available_bytes < reserve;
        let healthy = memory.available_bytes >= reserve.saturating_add(128 * MIB);
        pressure.low = if low {
            pressure.low.saturating_add(1)
        } else {
            0
        };
        pressure.healthy = if healthy {
            pressure.healthy.saturating_add(1)
        } else {
            0
        };
        let Ok(mut state) = self.0.view.lock() else {
            return;
        };
        let transition = match state.safety {
            Safety::Normal if pressure.low >= 2 => Some((
                Safety::Throttled,
                "Available RAM is below the configured reserve. New requests paused.",
            )),
            Safety::Throttled if pressure.low >= 4 => Some((
                Safety::Stopped,
                "Sustained RAM pressure. Cancelled work and released the model.",
            )),
            Safety::Throttled | Safety::Stopped if pressure.healthy >= 4 => Some((
                Safety::Recovering,
                "RAM recovered. Checking sustained headroom.",
            )),
            Safety::Recovering if pressure.low >= 2 => {
                Some((Safety::Stopped, "RAM pressure returned during recovery."))
            }
            Safety::Recovering if pressure.healthy >= 8 => {
                Some((Safety::Normal, "RAM headroom is stable."))
            }
            _ => None,
        };
        let Some((safety, reason)) = transition else {
            return;
        };
        state.safety = safety;
        if state.action_log.len() == LOG_LIMIT {
            state.action_log.pop_front();
        }
        state.action_log.push_back(Action {
            timestamp_ms: sample.timestamp_ms,
            safety,
            reason,
        });
        drop(state);
        drop(pressure);
        if safety == Safety::Stopped {
            self.0.protective_stop.store(true, Ordering::Release);
            self.0.cancel.store(true, Ordering::Release);
            if let Ok(mut session) = self.0.session.try_lock()
                && let Ok(mut state) = self.0.view.lock()
            {
                *session = None;
                clear_model(&mut state, WorkerStatus::Stopped);
            }
        }
    }
}

fn clear_model(state: &mut RuntimeView, worker: WorkerStatus) {
    state.worker = worker;
    state.context = None;
    state.device = None;
    state.memory_limit_mib = None;
    state.load_ms = None;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelView {
    entry: &'static ModelEntry,
    catalog_version: u16,
    local_path: String,
    managed_model: bool,
    default_context: usize,
    estimated_ram_mib: u64,
    cuda_built: bool,
}

#[tauri::command]
pub fn model_library(inference: State<'_, Inference>) -> Result<ModelView, String> {
    let managed = crate::model_files::managed_path(&inference.0);
    let managed_model = managed.is_file();
    let path = std::env::var_os("ALIR_MODEL_FILE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| managed_model.then_some(managed))
        .or_else(|| {
            let filename = &catalog::catalog().model.file_name;
            let cwd = std::env::current_dir().ok()?;
            let executable = std::env::current_exe().ok()?;
            let installed = executable.parent()?.join("../Models");
            [installed, cwd.join("Models"), cwd.join("../Models")]
                .into_iter()
                .map(|dir| dir.join("Qwen3-0.6B-Q4_K_M").join(filename))
                .find(|path| path.is_file())
        });
    Ok(ModelView {
        entry: &catalog::catalog().model,
        catalog_version: catalog::catalog().version,
        local_path: path
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        managed_model,
        default_context: catalog::DEFAULT_CONTEXT,
        estimated_ram_mib: catalog::estimated_memory(catalog::DEFAULT_CONTEXT)
            .map_err(string)?
            .div_ceil(MIB),
        cuda_built: cfg!(feature = "cuda"),
    })
}

#[tauri::command]
pub fn runtime_status(inference: State<'_, Inference>) -> Result<RuntimeView, String> {
    inference
        .0
        .view
        .lock()
        .map(|view| view.clone())
        .map_err(|_| "Runtime status unavailable".into())
}

#[tauri::command]
pub fn runtime_preferences(
    inference: State<'_, Inference>,
    profile: Profile,
    offline: bool,
) -> Result<(), String> {
    let mut view = inference
        .0
        .view
        .lock()
        .map_err(|_| "Runtime status unavailable")?;
    let settings = serde_json::to_vec(&Preferences { profile, offline }).map_err(string)?;
    crate::resources::write_atomic(&inference.0.data_dir.join("runtime.json"), &settings)
        .map_err(string)?;
    inference.0.offline.store(offline, Ordering::Release);
    view.profile = profile;
    view.offline = offline;
    Ok(())
}

#[tauri::command]
pub async fn load_local_model(
    inference: State<'_, Inference>,
    resources: State<'_, ResourceState>,
    diagnostics: State<'_, Diagnostics>,
    path: PathBuf,
    context: usize,
    adapter_id: Option<String>,
) -> Result<(), String> {
    let report = hardware_report(diagnostics).await?;
    let runtime = inference.inner().clone();
    let permissions = resources.shared_permissions();
    tauri::async_runtime::spawn_blocking(move || {
        let mut session = runtime.lock_session()?;
        let settings = permissions
            .lock()
            .map_err(|_| "Resource state unavailable")?
            .clone();
        let profile = runtime
            .0
            .view
            .lock()
            .map_err(|_| "Runtime status unavailable")?
            .profile;
        let plan = plan_load(&settings, &report, profile, path, context, adapter_id)?;
        {
            let mut view = runtime
                .0
                .view
                .lock()
                .map_err(|_| "Runtime status unavailable")?;
            if view.safety != Safety::Normal {
                return Err("Waiting for system RAM headroom to stabilize".into());
            }
            clear_model(&mut view, WorkerStatus::Loading);
            view.benchmark = None;
        }
        runtime
            .0
            .pressure
            .lock()
            .map_err(|_| "Memory monitor unavailable")?
            .reserve_bytes = u64::from(settings.ram.reserve_mib.max(128)) * MIB;
        *session = None;
        runtime.0.cancel.store(false, Ordering::Release);
        runtime.0.protective_stop.store(false, Ordering::Release);
        let exe = std::env::current_exe()
            .map_err(string)?
            .with_file_name("alir-worker.exe");
        let device = plan.0.device.clone();
        let result = Session::load(&exe, plan.0, plan.1);
        let mut view = runtime
            .0
            .view
            .lock()
            .map_err(|_| "Runtime status unavailable")?;
        match result {
            Ok((loaded, load_ms))
                if view.safety != Safety::Stopped
                    && !runtime.0.protective_stop.load(Ordering::Acquire) =>
            {
                *session = Some(loaded);
                view.worker = WorkerStatus::Ready;
                view.device = Some(device);
                view.context = Some(context);
                view.memory_limit_mib = Some(plan.1 / MIB);
                // This build has no validated CPU temperature provider.
                view.effective_profile = Profile::Eco;
                view.load_ms = Some(load_ms);
                Ok(())
            }
            Ok(_) => {
                clear_model(&mut view, WorkerStatus::Stopped);
                Err("Loading stopped because RAM pressure exceeded the reserve".into())
            }
            Err(error) => {
                clear_model(&mut view, WorkerStatus::Stopped);
                Err(error.to_string())
            }
        }
    })
    .await
    .map_err(string)?
}

fn plan_load(
    resources: &ResourcePermissions,
    report: &HardwareCapabilityReport,
    profile: Profile,
    path: PathBuf,
    context: usize,
    adapter_id: Option<String>,
) -> Result<(Load, u64), String> {
    let needed = catalog::estimated_memory(context).map_err(string)?;
    let available = report
        .telemetry
        .memory
        .value
        .as_ref()
        .ok_or("Available RAM could not be measured")?
        .available_bytes;
    let threads = report
        .logical_processors
        .ok_or("Processor count unavailable")?;
    let (device, threads, budget) = match adapter_id {
        None => {
            let limits = resources.cpu_limits(threads, available).map_err(string)?;
            let threads = match profile {
                Profile::Eco => 1,
                Profile::Balanced | Profile::Performance => limits.threads.min(2),
            };
            (Placement::Cpu, threads, limits.memory_bytes)
        }
        Some(id) => {
            let permission = resources.gpu_permission(&id).map_err(string)?;
            if permission.compute_percent.is_some() {
                return Err("CUDA compute-percentage enforcement is unavailable. Clear the compute target to use this adapter.".into());
            }
            let adapter = report
                .adapters
                .as_ref()
                .and_then(|adapters| adapters.iter().find(|gpu| gpu.id == id))
                .ok_or("The selected adapter is absent. Rescan hardware.")?;
            if !cfg!(feature = "cuda") || adapter.vendor_id != 0x10de || adapter.software {
                return Err(
                    "This adapter has no supported inference backend in the current build".into(),
                );
            }
            let gpu_budget = (u64::from(permission.budget_mib) * MIB).min(adapter.dedicated_bytes);
            let gpu_needed = catalog::estimated_gpu_memory(context).map_err(string)?;
            if gpu_needed > gpu_budget {
                return Err(format!(
                    "The model needs an estimated {} MiB of dedicated GPU memory for this context",
                    gpu_needed.div_ceil(MIB)
                ));
            }
            if !resources.ram.allowed {
                return Err(
                    "GPU inference also requires explicit RAM permission for the worker".into(),
                );
            }
            let budget = (u64::from(resources.ram.budget_mib) * MIB)
                .min(available.saturating_sub(u64::from(resources.ram.reserve_mib.max(128)) * MIB));
            (
                Placement::Cuda {
                    adapter_id: id,
                    memory_bytes: gpu_budget,
                },
                1,
                budget,
            )
        }
    };
    if budget < needed {
        return Err(format!(
            "This context requires an estimated {} MiB. Only {} MiB fits within the RAM limit and available system headroom.",
            needed.div_ceil(MIB),
            budget / MIB
        ));
    }
    if path.as_os_str().is_empty() || !path.is_absolute() && path.components().count() < 2 {
        return Err("Choose the full local path to the GGUF model".into());
    }
    Ok((
        Load {
            path,
            context,
            threads,
            device,
        },
        budget,
    ))
}

#[tauri::command]
pub fn unload_local_model(inference: State<'_, Inference>) -> Result<(), String> {
    let mut session = inference.lock_session()?;
    inference.clear_for_policy_change(&mut session)
}

#[tauri::command]
pub fn stop_generation(inference: State<'_, Inference>) -> Result<(), String> {
    let view = inference
        .0
        .view
        .lock()
        .map_err(|_| "Runtime status unavailable")?;
    if view.worker == WorkerStatus::Generating {
        inference.0.cancel.store(true, Ordering::Release);
    }
    Ok(())
}

#[tauri::command]
pub async fn generate_chat(
    inference: State<'_, Inference>,
    request: Generate,
    output: Channel<String>,
) -> Result<GenerationStats, String> {
    let runtime = inference.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        run_once(&runtime, request, false, |chunk| output.send(chunk).is_ok())
    })
    .await
    .map_err(string)?
}

#[tauri::command]
pub async fn benchmark_model(inference: State<'_, Inference>) -> Result<GenerationStats, String> {
    let runtime = inference.inner().clone();
    let request = Generate {
        messages: vec![Message {
            role: Role::User,
            content: "In three short sentences, explain how rain forms.".into(),
        }],
        max_tokens: 32,
        greedy: true,
    };
    tauri::async_runtime::spawn_blocking(move || run_once(&runtime, request, true, |_| true))
        .await
        .map_err(string)?
}

fn run_once(
    runtime: &Inference,
    request: Generate,
    benchmark: bool,
    output: impl FnMut(String) -> bool,
) -> Result<GenerationStats, String> {
    let mut session = runtime.lock_session()?;
    let worker = session
        .as_mut()
        .ok_or("Load or reload the model before sending a message.")?;
    {
        let mut view = runtime
            .0
            .view
            .lock()
            .map_err(|_| "Runtime status unavailable")?;
        if view.safety != Safety::Normal || runtime.0.protective_stop.load(Ordering::Acquire) {
            return Err(
                "Generation is paused for RAM pressure. Reload after system headroom recovers."
                    .into(),
            );
        }
        runtime.0.cancel.store(false, Ordering::Release);
        view.worker = WorkerStatus::Generating;
    }
    let result = worker.generate(request, &runtime.0.cancel, output);
    let mut view = runtime
        .0
        .view
        .lock()
        .map_err(|_| "Runtime status unavailable")?;
    if matches!(result, Err(SessionError::Worker(_)))
        || runtime.0.protective_stop.load(Ordering::Acquire)
    {
        *session = None;
        clear_model(&mut view, WorkerStatus::Stopped);
    } else {
        view.worker = WorkerStatus::Ready;
        if benchmark && let Ok(stats) = &result {
            view.benchmark = Some(stats.clone());
        }
    }
    result.map_err(string)
}

fn string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alir_runtime::hardware::{Memory, Reading, SensorConfidence};

    #[test]
    fn pressure_stops_inference_and_requires_recovery_dwell() {
        let runtime = Inference::open(Path::new("alir-test-unused-directory"));
        runtime.0.pressure.lock().unwrap().reserve_bytes = 256 * MIB;
        let missing = Reading {
            confidence: SensorConfidence::Unavailable,
            value: None,
            timestamp_ms: None,
        };
        let mut sample = TelemetrySample {
            timestamp_ms: 1,
            cpu_percent: missing.clone(),
            memory: Reading {
                confidence: SensorConfidence::Valid,
                value: Some(Memory {
                    total_bytes: 4096 * MIB,
                    available_bytes: 200 * MIB,
                }),
                timestamp_ms: Some(1),
            },
            cpu_temperature_c: missing,
        };
        runtime.observe(&sample);
        assert!(runtime.0.view.lock().unwrap().safety == Safety::Normal);
        runtime.observe(&sample);
        assert!(runtime.0.view.lock().unwrap().safety == Safety::Throttled);
        for _ in 0..2 {
            runtime.observe(&sample);
        }
        assert!(runtime.0.view.lock().unwrap().safety == Safety::Stopped);
        assert!(runtime.0.cancel.load(Ordering::Acquire));
        sample.memory.value.as_mut().unwrap().available_bytes = 512 * MIB;
        for _ in 0..4 {
            runtime.observe(&sample);
        }
        assert!(runtime.0.view.lock().unwrap().safety == Safety::Recovering);
        for _ in 0..4 {
            runtime.observe(&sample);
        }
        assert!(runtime.0.view.lock().unwrap().safety == Safety::Normal);
        assert!(runtime.0.protective_stop.load(Ordering::Acquire));
    }
}
