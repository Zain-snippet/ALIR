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
pub const DEFAULT_MODEL: &str = "qwen3-0.6b-q4-k-m";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub version: u16,
    pub models: Vec<ModelEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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
    pub embedding_length: u64,
    pub layers: usize,
    pub split_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<LocalGeometry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalGeometry {
    pub vocab: u64,
    pub kv_width: u64,
    pub max_context: usize,
    #[serde(default)]
    pub format: WeightFormat,
    #[serde(default)]
    pub assets: Vec<ModelAsset>,
    #[serde(default)]
    pub chat: Option<ChatFormat>,
    #[serde(default)]
    pub dense_f32_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeightFormat {
    #[default]
    Gguf,
    Safetensors,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatFormat {
    Qwen2,
    Qwen3,
    Llama3,
    Llama2,
    Mistral,
    Gemma,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelAsset {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let catalog: Catalog = serde_json::from_str(include_str!("../models/catalog.json"))
            .expect("built-in model catalog must be valid");
        assert_eq!(catalog.version, 2);
        catalog
    })
}

pub fn model(id: &str) -> Result<&'static ModelEntry> {
    catalog()
        .models
        .iter()
        .find(|model| model.id == id)
        .with_context(|| format!("Unknown catalog model {id}"))
}

pub fn open_verified(path: &Path, entry: &ModelEntry) -> Result<File> {
    let mut file =
        open_read_only(path).with_context(|| format!("open model {}", path.display()))?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() == entry.model_bytes,
        "Model has the wrong file size for {} {}",
        entry.name,
        entry.quantization
    );
    ensure!(
        fingerprint(&mut file, entry.model_bytes)? == entry.sha256,
        "Model SHA-256 changed. Choose the matching file or import the replacement."
    );
    Ok(file)
}

pub(crate) fn fingerprint(file: &mut File, bytes: u64) -> Result<String> {
    file.rewind()?;
    let mut sha = Sha256::new();
    let hashed = std::io::copy(&mut (&mut *file).take(bytes), &mut sha)?;
    ensure!(
        hashed == bytes && file.metadata()?.len() == bytes,
        "Model file changed while reading it"
    );
    file.rewind()?;
    Ok(format!("{:x}", sha.finalize()))
}

impl ModelAsset {
    pub fn inspect(path: &Path, name: String, max_bytes: u64) -> Result<Self> {
        let mut file = open_read_only(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && (1..=max_bytes).contains(&meta.len()),
            "Invalid size for {name}"
        );
        Ok(Self {
            name,
            bytes: meta.len(),
            sha256: fingerprint(&mut file, meta.len())?,
        })
    }

    pub fn open_verified(&self, directory: &Path) -> Result<File> {
        ensure!(
            Path::new(&self.name)
                .file_name()
                .is_some_and(|name| name == self.name.as_str())
                && !self.name.contains([':', '/', '\\']),
            "Invalid model asset name"
        );
        let mut file = open_read_only(&directory.join(&self.name))
            .with_context(|| format!("Open {}", self.name))?;
        ensure!(
            file.metadata()?.is_file()
                && file.metadata()?.len() == self.bytes
                && fingerprint(&mut file, self.bytes)? == self.sha256,
            "{} changed. Import the model again.",
            self.name
        );
        Ok(file)
    }
}

#[cfg(windows)]
pub(crate) fn open_read_only(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(not(windows))]
pub(crate) fn open_read_only(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

pub fn estimated_memory(context: usize) -> Result<u64> {
    model(DEFAULT_MODEL)?.estimated_ram(context)
}

impl ModelEntry {
    pub fn weight_format(&self) -> WeightFormat {
        self.local
            .as_ref()
            .map_or(WeightFormat::Gguf, |local| local.format)
    }

    pub fn chat_format(&self) -> ChatFormat {
        self.local.as_ref().and_then(|local| local.chat).unwrap_or(
            match self.architecture.as_str() {
                "qwen2" => ChatFormat::Qwen2,
                "qwen3" => ChatFormat::Qwen3,
                "mistral" => ChatFormat::Mistral,
                "llama" => ChatFormat::Llama3,
                _ => ChatFormat::Gemma,
            },
        )
    }

    pub fn max_context(&self) -> usize {
        self.local
            .as_ref()
            .map_or(MAX_CONTEXT, |local| local.max_context.min(MAX_CONTEXT))
    }

    pub fn estimated_ram(&self, context: usize) -> Result<u64> {
        // Qwen's native CPU load and prefill exceeded the disk-weight estimate.
        // This allowance includes Candle's temporary tensor and backend allocations.
        self.estimated_tensor_memory(
            context,
            (1292 + if self.embedding_length > 1024 { 512 } else { 0 }) * MIB,
            4,
        )
    }

    pub fn estimated_gpu(&self, context: usize) -> Result<u64> {
        self.estimated_tensor_memory(context, 192 * MIB, 2)
    }

    fn estimated_tensor_memory(
        &self,
        context: usize,
        workspace: u64,
        float_bytes: u64,
    ) -> Result<u64> {
        validate_context(context)?;
        ensure!(
            context <= self.max_context(),
            "This model supports at most {} context tokens in ALIR",
            self.max_context()
        );
        let (vocab, kv_width) = self
            .local
            .as_ref()
            .map_or((151_936, 8 * 128), |local| (local.vocab, local.kv_width));
        let dense = self.weight_format() == WeightFormat::Safetensors;
        let kv_elements = (context as u64)
            .saturating_mul(self.layers as u64)
            .saturating_mul(kv_width)
            .saturating_mul(2);
        let (weights, kv) = if dense {
            let bytes = self
                .local
                .as_ref()
                .and_then(|local| local.dense_f32_bytes)
                .unwrap_or_else(|| self.model_bytes.saturating_mul(2));
            (
                (bytes / 4).saturating_mul(float_bytes),
                kv_elements.saturating_mul(float_bytes),
            )
        } else {
            let embedding = vocab
                .saturating_mul(self.embedding_length)
                .saturating_mul(4);
            (
                self.model_bytes.saturating_add(embedding),
                kv_elements.saturating_mul(4),
            )
        };
        Ok(weights.saturating_add(kv).saturating_add(workspace))
    }
}

pub fn validate_context(context: usize) -> Result<()> {
    ensure!(
        (256..=MAX_CONTEXT).contains(&context),
        "Context must be 256–{MAX_CONTEXT} tokens"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_and_fit_bounds_are_consistent() {
        let default = model(DEFAULT_MODEL).unwrap();
        assert!(
            catalog()
                .models
                .iter()
                .all(|entry| entry.sha256.len() == 64)
        );
        assert!(estimated_memory(DEFAULT_CONTEXT).unwrap() > default.model_bytes);
        assert!(
            model("qwen3-1.7b-q4-k-m")
                .unwrap()
                .estimated_ram(DEFAULT_CONTEXT)
                .unwrap()
                > default.estimated_ram(DEFAULT_CONTEXT).unwrap()
        );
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
