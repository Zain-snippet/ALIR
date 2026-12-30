use serde::{Deserialize, Serialize};

const MIB: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CpuPermission {
    pub allowed: bool,
    pub max_threads: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RamPermission {
    pub allowed: bool,
    pub budget_mib: u32,
    pub reserve_mib: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GpuPermission {
    pub adapter_id: String,
    pub allowed: bool,
    pub budget_mib: u32,
    pub compute_percent: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourcePermissions {
    pub cpu: CpuPermission,
    pub ram: RamPermission,
    pub gpus: Vec<GpuPermission>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuLimits {
    pub threads: u32,
    pub memory_bytes: u64,
}

impl Default for ResourcePermissions {
    fn default() -> Self {
        Self {
            cpu: CpuPermission {
                allowed: false,
                max_threads: 1,
            },
            ram: RamPermission {
                allowed: false,
                budget_mib: 1536,
                reserve_mib: 384,
            },
            gpus: Vec::new(),
        }
    }
}

impl ResourcePermissions {
    pub fn cpu_limits(
        &self,
        detected_threads: u32,
        available_bytes: u64,
    ) -> Result<CpuLimits, &'static str> {
        if !self.cpu.allowed {
            return Err("CPU inference requires permission");
        }
        if !self.ram.allowed {
            return Err("Model memory requires RAM permission");
        }
        if self.cpu.max_threads == 0 || self.cpu.max_threads > detected_threads {
            return Err("The CPU thread budget exceeds detected capacity");
        }
        let reserve = u64::from(self.ram.reserve_mib.max(128)) * MIB;
        let remaining = available_bytes.saturating_sub(reserve);
        let memory_bytes = remaining.min(u64::from(self.ram.budget_mib) * MIB);
        if memory_bytes == 0 {
            return Err("No RAM remains within the configured budget and reserve");
        }
        Ok(CpuLimits {
            threads: self.cpu.max_threads,
            memory_bytes,
        })
    }

    pub fn gpu_permission(&self, adapter_id: &str) -> Result<&GpuPermission, &'static str> {
        self.gpus
            .iter()
            .find(|gpu| gpu.adapter_id == adapter_id && gpu.allowed)
            .ok_or("This GPU requires explicit permission")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_and_ram_consent_are_independent() {
        let mut permissions = ResourcePermissions::default();
        permissions.gpus.push(GpuPermission {
            adapter_id: "adapter-1".into(),
            allowed: true,
            budget_mib: 256,
            compute_percent: None,
        });
        assert_eq!(
            permissions.cpu_limits(8, 4096 * MIB),
            Err("CPU inference requires permission")
        );
        permissions.cpu.allowed = true;
        assert_eq!(
            permissions.cpu_limits(8, 4096 * MIB),
            Err("Model memory requires RAM permission")
        );
        permissions.ram.allowed = true;
        assert_eq!(
            permissions.cpu_limits(8, 4096 * MIB).unwrap().memory_bytes,
            1536 * MIB
        );
    }

    #[test]
    fn memory_pressure_respects_the_user_reserve() {
        let mut permissions = ResourcePermissions::default();
        permissions.ram.reserve_mib = 512;
        permissions.cpu.allowed = true;
        permissions.ram.allowed = true;
        assert_eq!(
            permissions.cpu_limits(8, 768 * MIB).unwrap().memory_bytes,
            256 * MIB
        );
        assert!(permissions.cpu_limits(8, 512 * MIB).is_err());
    }

    #[test]
    fn explicit_gpu_permission_never_carries_over_to_another_adapter() {
        let mut permissions = ResourcePermissions::default();
        permissions.gpus.push(GpuPermission {
            adapter_id: "adapter-on".into(),
            allowed: true,
            budget_mib: 128,
            compute_percent: None,
        });
        permissions.gpus.push(GpuPermission {
            adapter_id: "adapter-off".into(),
            allowed: false,
            budget_mib: 256,
            compute_percent: None,
        });
        assert!(permissions.gpu_permission("adapter-on").is_ok());
        assert!(permissions.gpu_permission("adapter-off").is_err());
        assert!(permissions.gpu_permission("unrecognized").is_err());
    }
}
