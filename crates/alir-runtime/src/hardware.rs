use serde::Serialize;
use std::{
    collections::VecDeque,
    os::windows::ffi::OsStrExt,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIFactory1,
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{GetActiveProcessorCount, GetSystemTimes},
    },
};

const HISTORY_SIZE: usize = 60;
const STALE_AFTER: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum SensorConfidence {
    Valid,
    Stale,
    Unavailable,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading<T> {
    pub confidence: SensorConfidence,
    pub value: Option<T>,
    pub timestamp_ms: Option<u64>,
}

impl<T> Reading<T> {
    fn unavailable() -> Self {
        Self {
            confidence: SensorConfidence::Unavailable,
            value: None,
            timestamp_ms: None,
        }
    }

    fn from_value(value: Option<T>, now: u64) -> Self {
        match value {
            Some(value) => Self {
                confidence: SensorConfidence::Valid,
                value: Some(value),
                timestamp_ms: Some(now),
            },
            None => Self::unavailable(),
        }
    }

    fn mark_stale(&mut self) {
        if self.confidence == SensorConfidence::Valid {
            self.confidence = SensorConfidence::Stale;
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Adapter {
    pub id: String,
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_bytes: u64,
    pub shared_bytes: u64,
    pub software: bool,
    pub temperature_c: Reading<f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareCapabilityReport {
    pub timestamp_ms: u64,
    pub os: String,
    pub architecture: &'static str,
    pub cpu: String,
    pub logical_processors: Option<u32>,
    pub instruction_sets: Vec<&'static str>,
    pub storage_available_bytes: Option<u64>,
    pub adapters: Option<Vec<Adapter>>,
    pub adapter_error: Option<String>,
    pub telemetry: TelemetrySample,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySample {
    pub timestamp_ms: u64,
    pub cpu_percent: Reading<f64>,
    pub memory: Reading<Memory>,
    pub cpu_temperature_c: Reading<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Default)]
pub struct Telemetry {
    previous_cpu: Option<(u64, u64)>,
    last_sample: Option<Instant>,
    samples: VecDeque<TelemetrySample>,
}

impl Telemetry {
    pub fn sample(&mut self) -> TelemetrySample {
        let elapsed_since_last = self
            .last_sample
            .replace(Instant::now())
            .map(|then| then.elapsed());
        if elapsed_since_last.is_some_and(|gap| gap > STALE_AFTER) {
            self.previous_cpu = None;
            if let Some(previous) = self.samples.back_mut() {
                previous.cpu_percent.mark_stale();
                previous.memory.mark_stale();
            }
        }
        let cpu = cpu_ticks();
        let cpu_percent = self
            .previous_cpu
            .zip(cpu)
            .and_then(|(last, current)| cpu_usage(last, current));
        self.previous_cpu = cpu;
        let timestamp_ms = now_ms();
        let sample = TelemetrySample {
            timestamp_ms,
            cpu_percent: Reading::from_value(cpu_percent, timestamp_ms),
            memory: Reading::from_value(memory(), timestamp_ms),
            cpu_temperature_c: Reading::unavailable(),
        };
        if self.samples.len() == HISTORY_SIZE {
            self.samples.pop_front();
        }
        self.samples.push_back(sample.clone());
        sample
    }

    pub fn history(&self) -> Vec<TelemetrySample> {
        self.samples.iter().cloned().collect()
    }
}

impl HardwareCapabilityReport {
    pub fn scan(data_dir: &Path, telemetry: TelemetrySample) -> Self {
        let version = windows_version::OsVersion::current();
        let (adapters, adapter_error) = match adapters() {
            Ok(adapters) => (Some(adapters), None),
            Err(error) => (
                None,
                Some(format!(
                    "Windows adapter enumeration failed ({:#x})",
                    error.code().0
                )),
            ),
        };
        // SAFETY: 0xffff requests the active count across all processor groups.
        let threads = unsafe { GetActiveProcessorCount(0xffff) };
        Self {
            timestamp_ms: now_ms(),
            os: format!(
                "Windows {}.{}.{}",
                version.major, version.minor, version.build
            ),
            architecture: std::env::consts::ARCH,
            cpu: cpu_name(),
            logical_processors: (threads != 0).then_some(threads),
            instruction_sets: instruction_sets(),
            storage_available_bytes: disk_free(data_dir),
            adapters,
            adapter_error,
            telemetry,
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn cpu_usage(previous: (u64, u64), current: (u64, u64)) -> Option<f64> {
    let idle = current.0.checked_sub(previous.0)?;
    let total = current.1.checked_sub(previous.1)?;
    (total > 0 && idle <= total).then(|| (total - idle) as f64 * 100.0 / total as f64)
}

fn cpu_ticks() -> Option<(u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: all three outputs point to valid FILETIME structures.
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks =
        |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Some((ticks(idle), ticks(kernel).checked_add(ticks(user))?))
}

fn memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is initialized with the required size and is writable.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(Memory {
        total_bytes: status.ullTotalPhys,
        available_bytes: status.ullAvailPhys,
    })
}

fn disk_free(path: &Path) -> Option<u64> {
    let drive: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0;
    // SAFETY: path is null-terminated and the caller-available count is a writable output.
    let result = unsafe {
        GetDiskFreeSpaceExW(
            drive.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (result != 0).then_some(available)
}

fn adapters() -> windows::core::Result<Vec<Adapter>> {
    // SAFETY: CreateDXGIFactory1 returns the requested DXGI COM interface.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    let mut devices = Vec::new();
    for index in 0.. {
        // SAFETY: factory is live and each output interface is managed by its wrapper.
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(error),
        };
        // SAFETY: adapter is a live IDXGIAdapter1 interface.
        let desc = unsafe { adapter.GetDesc1() }?;
        let end = desc
            .Description
            .iter()
            .position(|&char| char == 0)
            .unwrap_or(desc.Description.len());
        devices.push(Adapter {
            id: format!(
                "{:08x}:{:08x}",
                desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
            ),
            name: String::from_utf16_lossy(&desc.Description[..end]),
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            dedicated_bytes: desc.DedicatedVideoMemory as u64,
            shared_bytes: desc.SharedSystemMemory as u64,
            software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            temperature_c: Reading::unavailable(),
        });
    }
    Ok(devices)
}

#[cfg(target_arch = "x86_64")]
fn cpu_name() -> String {
    use std::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return "Unavailable".to_string();
    }
    let mut name = Vec::with_capacity(48);
    for leaf in 0x8000_0002..=0x8000_0004 {
        let result = __cpuid(leaf);
        for register in [result.eax, result.ebx, result.ecx, result.edx] {
            name.extend_from_slice(&register.to_le_bytes());
        }
    }
    String::from_utf8_lossy(&name)
        .trim_matches(['\0', ' '])
        .to_string()
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_name() -> String {
    "Unavailable".to_string()
}

#[cfg(target_arch = "x86_64")]
fn instruction_sets() -> Vec<&'static str> {
    [
        ("SSE2", std::is_x86_feature_detected!("sse2")),
        ("SSE4.1", std::is_x86_feature_detected!("sse4.1")),
        ("AVX", std::is_x86_feature_detected!("avx")),
        ("AVX2", std::is_x86_feature_detected!("avx2")),
        ("FMA", std::is_x86_feature_detected!("fma")),
    ]
    .into_iter()
    .filter_map(|(name, available)| available.then_some(name))
    .collect()
}

#[cfg(not(target_arch = "x86_64"))]
fn instruction_sets() -> Vec<&'static str> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_cpu_usage_and_rejects_reset_or_inconsistent_counters() {
        assert_eq!(cpu_usage((10, 50), (60, 150)), Some(50.0));
        assert_eq!(cpu_usage((10, 50), (10, 50)), None);
        assert_eq!(cpu_usage((10, 50), (0, 5)), None);
        assert_eq!(cpu_usage((10, 50), (100, 80)), None);
    }

    #[test]
    fn marks_old_readings_stale_without_converting_absence_to_a_value() {
        let mut sample = Reading::from_value(Some(40), 1);
        sample.mark_stale();
        assert_eq!(sample.confidence, SensorConfidence::Stale);
        assert_eq!(sample.value, Some(40));
        let mut missing = Reading::<f32>::unavailable();
        missing.mark_stale();
        assert_eq!(missing.confidence, SensorConfidence::Unavailable);
        assert_eq!(missing.value, None);
    }

    #[test]
    fn caps_history_and_samples_real_hardware() {
        let mut telemetry = Telemetry::default();
        for _ in 0..HISTORY_SIZE + 2 {
            telemetry.sample();
        }
        assert_eq!(telemetry.history().len(), HISTORY_SIZE);
        let report = HardwareCapabilityReport::scan(
            &std::env::current_dir().unwrap(),
            telemetry.history().pop().unwrap(),
        );
        assert!(report.telemetry.memory.value.unwrap().total_bytes > 0);
        assert!(report.logical_processors.unwrap() > 0);
        assert!(report.storage_available_bytes.is_some());
        assert_eq!(
            report.telemetry.cpu_temperature_c.confidence,
            SensorConfidence::Unavailable
        );
    }
}
