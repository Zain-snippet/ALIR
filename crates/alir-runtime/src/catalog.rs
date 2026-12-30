use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
    sync::OnceLock,
};

const MIB: u64 = 1024 * 1024;
pub const DEFAULT_CONTEXT: usize = 768;
pub const MAX_CONTEXT: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub version: u16,
    pub model: ModelEntry,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    pub file_name: String,
    pub model_bytes: u64,
    pub sha256: String,
    pub architecture: String,
    pub quantization: String,
    pub download_url: String,
}

pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let catalog: Catalog = serde_json::from_str(include_str!("../models/catalog.json"))
            .expect("built-in model catalog must be valid");
        assert_eq!(catalog.version, 1);
        catalog
    })
}

pub fn open_verified(path: &Path) -> Result<File> {
    let mut file =
        open_read_only(path).with_context(|| format!("open model {}", path.display()))?;
    let metadata = file.metadata()?;
    let entry = &catalog().model;
    ensure!(
        metadata.is_file() && metadata.len() == entry.model_bytes,
        "Model has the wrong file size for {} {}",
        entry.name,
        entry.quantization
    );
    let mut sha = Sha256::new();
    std::io::copy(&mut (&mut file).take(entry.model_bytes + 1), &mut sha)?;
    ensure!(
        format!("{:x}", sha.finalize()) == entry.sha256,
        "Model SHA-256 does not match the trusted catalog"
    );
    file.rewind()?;
    Ok(file)
}

#[cfg(windows)]
fn open_read_only(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(not(windows))]
fn open_read_only(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

pub fn estimated_memory(context: usize) -> Result<u64> {
    // Qwen's native CPU load and prefill exceeded the disk-weight estimate.
    // This allowance includes Candle's temporary tensor and backend allocations.
    estimated_tensor_memory(context, 1292 * MIB)
}

pub fn estimated_gpu_memory(context: usize) -> Result<u64> {
    estimated_tensor_memory(context, 192 * MIB)
}

fn estimated_tensor_memory(context: usize, workspace: u64) -> Result<u64> {
    ensure!(
        (256..=MAX_CONTEXT).contains(&context),
        "Context must be 256–{MAX_CONTEXT} tokens"
    );
    // Candle keeps quantized weights and dequantizes the token embeddings to f32.
    let embedding = 151_936 * 1024 * 4;
    // Qwen3 has 28 blocks, eight KV heads, 128 values per head, for both K and V.
    let kv = (context as u64) * 28 * 8 * 128 * 2 * 4;
    Ok(catalog().model.model_bytes + embedding + kv + workspace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_and_fit_bounds_are_consistent() {
        assert_eq!(catalog().model.sha256.len(), 64);
        assert!(estimated_memory(DEFAULT_CONTEXT).unwrap() > catalog().model.model_bytes);
        assert_eq!(
            estimated_memory(DEFAULT_CONTEXT).unwrap().div_ceil(MIB),
            2432
        );
        assert!(
            estimated_memory(MAX_CONTEXT).unwrap() > estimated_memory(DEFAULT_CONTEXT).unwrap()
        );
        assert!(estimated_memory(255).is_err());
        assert!(estimated_memory(MAX_CONTEXT + 1).is_err());
    }
}
