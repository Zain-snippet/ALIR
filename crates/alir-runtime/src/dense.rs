use crate::catalog::ModelEntry;
use anyhow::{Context, Result, bail, ensure};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::{gemma, gemma2, gemma3, llama, mistral, qwen2, qwen3};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};
use tokenizers::Tokenizer;

pub enum Dense {
    Llama(llama::Llama, Box<LlamaCache>),
    Mistral(mistral::Model),
    Gemma(gemma::Model),
    Gemma2(gemma2::Model),
    Gemma3(gemma3::Model),
    Qwen2(qwen2::ModelForCausalLM),
    Qwen3(qwen3::ModelForCausalLM),
}

pub struct LlamaCache {
    empty: llama::Cache,
    current: llama::Cache,
}

impl Dense {
    pub fn load(
        path: &Path,
        entry: &ModelEntry,
        device: &Device,
        context: usize,
    ) -> Result<(Self, Tokenizer, BTreeSet<u32>)> {
        let directory = path
            .parent()
            .context("Missing Safetensors model directory")?;
        let local = entry
            .local
            .as_ref()
            .context("Missing Safetensors import metadata")?;
        ensure!(
            (3..=66).contains(&local.assets.len()),
            "Invalid Safetensors asset manifest"
        );
        let asset = |name| {
            local
                .assets
                .iter()
                .find(|asset| asset.name == name)
                .with_context(|| format!("Missing {name} in the model import"))
        };
        let mut config: Value =
            serde_json::from_reader(asset("config.json")?.open_verified(directory)?)?;
        ensure!(
            config["model_type"].as_str() == Some(entry.architecture.as_str()),
            "The model configuration does not match the registered architecture"
        );
        let tokenizer = serde_json::from_reader(asset("tokenizer.json")?.open_verified(directory)?)
            .context("Read tokenizer.json")?;
        let eos = match &config["eos_token_id"] {
            Value::Array(ids) => ids
                .iter()
                .filter_map(Value::as_u64)
                .filter_map(|id| u32::try_from(id).ok())
                .collect(),
            value => value
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
                .into_iter()
                .collect(),
        };
        config["max_position_embeddings"] = Value::from(context);
        let dtype = if device.is_cpu() {
            DType::F32
        } else {
            DType::F16
        };
        let mut paths = Vec::new();
        let mut locked = Vec::new();
        for asset in local
            .assets
            .iter()
            .filter(|asset| asset.name.ends_with(".safetensors"))
        {
            locked.push(asset.open_verified(directory)?);
            paths.push(directory.join(&asset.name));
        }
        ensure!(!paths.is_empty(), "No verified Safetensors weights");
        #[cfg(windows)]
        // Each file stays open with FILE_SHARE_READ until Candle finishes materializing its tensors.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&paths, dtype, device)? };
        #[cfg(not(windows))]
        let vb = {
            ensure!(
                paths.len() == 1,
                "This platform requires a single Safetensors file"
            );
            use std::io::Read;
            let mut data = Vec::new();
            locked[0].read_to_end(&mut data)?;
            VarBuilder::from_buffered_safetensors(data, dtype, device)?
        };

        let weights = match entry.architecture.as_str() {
            "llama" => {
                let config =
                    serde_json::from_value::<llama::LlamaConfig>(config)?.into_config(false);
                let empty = llama::Cache::new(true, dtype, &config, device)?;
                let current = empty.clone();
                Self::Llama(
                    llama::Llama::load(vb, &config)?,
                    Box::new(LlamaCache { empty, current }),
                )
            }
            "mistral" => {
                let mut config: mistral::Config = serde_json::from_value(config)?;
                config.use_flash_attn = false;
                Self::Mistral(mistral::Model::new(&config, vb)?)
            }
            "qwen2" => Self::Qwen2(qwen2::ModelForCausalLM::new(
                &serde_json::from_value(config)?,
                vb,
            )?),
            "qwen3" => Self::Qwen3(qwen3::ModelForCausalLM::new(
                &serde_json::from_value(config)?,
                vb,
            )?),
            "gemma" => Self::Gemma(gemma::Model::new(
                false,
                &serde_json::from_value(config)?,
                vb,
            )?),
            "gemma2" => Self::Gemma2(gemma2::Model::new(
                false,
                &serde_json::from_value(config)?,
                vb,
            )?),
            "gemma3_text" => Self::Gemma3(gemma3::Model::new(
                false,
                &serde_json::from_value(config)?,
                vb,
            )?),
            _ => bail!("Unsupported Safetensors architecture"),
        };
        drop(locked);
        Ok((weights, tokenizer, eos))
    }

    pub fn forward(&mut self, input: &Tensor, pos: usize) -> candle_core::Result<Tensor> {
        let logits = match self {
            Self::Llama(model, cache) => return model.forward(input, pos, &mut cache.current),
            Self::Mistral(model) => model.forward(input, pos),
            Self::Gemma(model) => model.forward(input, pos),
            Self::Gemma2(model) => model.forward(input, pos),
            Self::Gemma3(model) => model.forward(input, pos),
            Self::Qwen2(model) => model.forward(input, pos),
            Self::Qwen3(model) => model.forward(input, pos),
        }?;
        logits.squeeze(1)?.to_dtype(DType::F32)
    }

    pub fn clear_kv_cache(&mut self) {
        match self {
            Self::Llama(_, cache) => cache.current = cache.empty.clone(),
            Self::Mistral(model) => model.clear_kv_cache(),
            Self::Gemma(model) => model.clear_kv_cache(),
            Self::Gemma2(model) => model.clear_kv_cache(),
            Self::Gemma3(model) => model.clear_kv_cache(),
            Self::Qwen2(model) => model.clear_kv_cache(),
            Self::Qwen3(model) => model.clear_kv_cache(),
        }
    }
}
