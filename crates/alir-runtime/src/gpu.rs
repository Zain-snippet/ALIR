use anyhow::{Result, bail};
use candle_core::Device;

pub const CUDA_BUILT: bool = cfg!(all(windows, feature = "cuda"));

#[cfg(not(all(windows, feature = "cuda-routing")))]
pub fn open_cuda(_adapter_id: &str) -> Result<Device> {
    bail!("This ALIR build has no CUDA inference backend");
}

#[cfg(all(windows, feature = "cuda-routing"))]
pub fn open_cuda(adapter_id: &str) -> Result<Device> {
    use anyhow::{Context, ensure};
    use std::ffi::{c_char, c_int, c_uint};

    ensure!(CUDA_BUILT, "This ALIR build has no CUDA inference backend");

    type Init = unsafe extern "system" fn(c_uint) -> c_int;
    type Count = unsafe extern "system" fn(*mut c_int) -> c_int;
    type Get = unsafe extern "system" fn(*mut c_int, c_int) -> c_int;
    type Luid = unsafe extern "system" fn(*mut c_char, *mut c_uint, c_int) -> c_int;

    let requested = parse_adapter_id(adapter_id).context("Invalid DXGI adapter identity")?;
    // SAFETY: the primary driver is loaded from Windows System32, not the current directory.
    let driver = unsafe {
        libloading::os::windows::Library::load_with_flags(
            "nvcuda.dll",
            libloading::os::windows::LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    .context("NVIDIA CUDA driver is unavailable")?;
    // SAFETY: symbol signatures match the CUDA Driver API and the driver remains loaded.
    let (init, count, get, luid) = unsafe {
        (
            driver.get::<Init>(b"cuInit\0")?,
            driver.get::<Count>(b"cuDeviceGetCount\0")?,
            driver.get::<Get>(b"cuDeviceGet\0")?,
            driver.get::<Luid>(b"cuDeviceGetLuid\0")?,
        )
    };
    let mut devices = 0;
    // SAFETY: both calls use the documented flags and writable count output.
    ensure!(
        unsafe { init(0) } == 0 && unsafe { count(&mut devices) } == 0,
        "Could not enumerate CUDA devices"
    );
    let mut selected = None;
    for ordinal in 0..devices {
        let mut device = 0;
        let mut device_luid = [0u8; 8];
        let mut node_mask = 0;
        // SAFETY: the CUDA device and lookup buffers are valid for the driver calls.
        let matches = unsafe {
            get(&mut device, ordinal) == 0
                && luid(device_luid.as_mut_ptr().cast(), &mut node_mask, device) == 0
        } && device_luid == requested;
        if matches {
            ensure!(
                node_mask == 1,
                "Linked or non-primary DXGI device nodes are unsupported"
            );
            ensure!(
                selected.replace(ordinal as usize).is_none(),
                "CUDA returned multiple ordinals for this adapter identity"
            );
        }
    }
    let Some(selected) = selected else {
        bail!("The allowed DXGI adapter is not available through CUDA");
    };
    Ok(Device::new_cuda(selected).context("Could not initialize the selected CUDA adapter")?)
}

#[cfg(any(test, windows))]
fn parse_adapter_id(id: &str) -> Option<[u8; 8]> {
    let (high, low) = id.split_once(':')?;
    if high.len() != 8 || low.len() != 8 {
        return None;
    }
    let high = u32::from_str_radix(high, 16).ok()?;
    let low = u32::from_str_radix(low, 16).ok()?;
    Some(((u64::from(high) << 32) | u64::from(low)).to_le_bytes())
}

#[cfg(windows)]
pub(crate) struct MemoryGuard {
    adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter3,
    budget: u64,
}

#[cfg(windows)]
impl MemoryGuard {
    pub fn new(adapter_id: &str, budget: u64, required: u64) -> Result<Self> {
        let guard = Self::open(adapter_id, budget)?;
        anyhow::ensure!(
            required <= guard.available()?,
            "Current local video-memory headroom does not fit the selected model and adapter budget"
        );
        Ok(guard)
    }

    pub fn open(adapter_id: &str, budget: u64) -> Result<Self> {
        use anyhow::Context;
        use windows::Win32::{
            Foundation::LUID,
            Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory4},
        };
        let identity = parse_adapter_id(adapter_id).context("Invalid DXGI adapter identity")?;
        let bits = u64::from_le_bytes(identity);
        // SAFETY: the factory and adapter wrappers validate the native COM interfaces.
        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }?;
        let adapter: IDXGIAdapter3 = unsafe {
            factory.EnumAdapterByLuid(LUID {
                HighPart: (bits >> 32) as i32,
                LowPart: bits as u32,
            })
        }?;
        Ok(Self { adapter, budget })
    }

    pub fn available(&self) -> Result<u64> {
        let info = self.query()?;
        Ok(self
            .budget
            .min(info.Budget)
            .saturating_sub(info.CurrentUsage))
    }

    pub fn check(&self) -> Result<()> {
        let info = self.query()?;
        anyhow::ensure!(
            info.CurrentUsage <= self.budget.min(info.Budget),
            "The worker exceeded the selected adapter's current video-memory budget"
        );
        Ok(())
    }

    fn query(&self) -> Result<windows::Win32::Graphics::Dxgi::DXGI_QUERY_VIDEO_MEMORY_INFO> {
        use windows::Win32::Graphics::Dxgi::{
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
        };
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: info is a writable DXGI memory information structure for node zero.
        unsafe {
            self.adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
        }?;
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_luid_and_rejects_ordinals() {
        assert_eq!(
            parse_adapter_id("11223344:55667788"),
            Some([0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11])
        );
        assert_eq!(parse_adapter_id("0"), None);
    }
}
