use crate::catalog::{
    ChatFormat, LocalGeometry, ModelAsset, ModelEntry, WeightFormat, open_read_only,
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
};

const JSON_LIMIT: u64 = 4 * 1024 * 1024;
const TOKENIZER_LIMIT: u64 = 48 * 1024 * 1024;

pub fn inspect(path: &Path) -> Result<ModelEntry> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("Invalid weight file name")?;
    let folder = path
        .parent()
        .context("Choose a model file inside its model directory")?;
    let config_text = read_json(&folder.join("config.json"))?;
    let architecture = config_text["model_type"]
        .as_str()
        .context("config.json is missing model_type")?;
    let chat = match architecture {
        "llama" => ChatFormat::Llama3,
        "mistral" => ChatFormat::Mistral,
        "gemma" | "gemma2" | "gemma3_text" => ChatFormat::Gemma,
        "qwen2" => ChatFormat::Qwen2,
        "qwen3" => ChatFormat::Qwen3,
        _ => anyhow::bail!(
            "Unsupported Safetensors model type {architecture}. Choose a supported text-only checkpoint."
        ),
    };
    ensure!(
        config_text
            .get("quantization_config")
            .is_none_or(Value::is_null),
        "Choose standard F16, BF16, or F32 weights. External quantization and adapter checkpoints require a different loader."
    );
    let dimension = |key: &str| {
        config_text[key]
            .as_u64()
            .with_context(|| format!("config.json is missing {key}"))
    };
    let hidden = dimension("hidden_size")?;
    let heads = dimension("num_attention_heads")?;
    let kv_heads = config_text["num_key_value_heads"].as_u64().unwrap_or(heads);
    let layers = usize::try_from(dimension("num_hidden_layers")?)?;
    let max_context = usize::try_from(dimension("max_position_embeddings")?)?;
    let vocab = dimension("vocab_size")?;
    ensure!(
        (1..=65_536).contains(&hidden)
            && (1..=1024).contains(&heads)
            && (1..=heads).contains(&kv_heads)
            && heads.is_multiple_of(kv_heads)
            && (1..=1024).contains(&layers)
            && (1..=2_000_000).contains(&vocab)
            && max_context >= 256,
        "Invalid model geometry in config.json"
    );
    let width = config_text["head_dim"].as_u64().unwrap_or(hidden / heads);
    ensure!(
        (1..=1024).contains(&width) && width.is_multiple_of(2),
        "Invalid attention head dimension"
    );

    let names = weight_names(folder, name)?;
    let mut assets = Vec::with_capacity(names.len() + 2);
    assets.push(ModelAsset::inspect(
        &folder.join("config.json"),
        "config.json".into(),
        JSON_LIMIT,
    )?);
    assets.push(
        ModelAsset::inspect(
            &folder.join("tokenizer.json"),
            "tokenizer.json".into(),
            TOKENIZER_LIMIT,
        )
        .context("Place the matching tokenizer.json next to config.json and the weights")?,
    );
    let mut model_bytes = 0_u64;
    let mut dense_f32_bytes = 0_u64;
    for name in names {
        let path = folder.join(&name);
        let bytes = f32_weight_bytes(&path)
            .with_context(|| format!("Read Safetensors header in {name}"))?;
        dense_f32_bytes = dense_f32_bytes
            .checked_add(bytes)
            .context("Model is too large")?;
        let asset = ModelAsset::inspect(&path, name, u64::MAX)?;
        model_bytes = model_bytes
            .checked_add(asset.bytes)
            .context("Model is too large")?;
        assets.push(asset);
    }
    let mut sha = Sha256::new();
    for asset in &assets {
        sha.update(asset.name.as_bytes());
        sha.update(asset.sha256.as_bytes());
    }
    let sha256 = format!("{:x}", sha.finalize());
    Ok(ModelEntry {
        id: format!("local-{sha256}"),
        name: folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(name)
            .to_owned(),
        file_name: name.to_owned(),
        model_bytes,
        sha256,
        architecture: architecture.to_owned(),
        quantization: "Safetensors".into(),
        download_url: String::new(),
        embedding_length: hidden,
        layers,
        split_supported: false,
        local: Some(LocalGeometry {
            vocab,
            kv_width: kv_heads * width,
            max_context,
            format: WeightFormat::Safetensors,
            assets,
            chat: Some(chat),
            dense_f32_bytes: Some(dense_f32_bytes),
        }),
    })
}

fn read_json(path: &Path) -> Result<Value> {
    let file = open_read_only(path).with_context(|| format!("Open {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= JSON_LIMIT,
        "Invalid model configuration size"
    );
    Ok(serde_json::from_reader(file.take(JSON_LIMIT + 1))?)
}

fn weight_name(name: &str) -> bool {
    !name.contains(['/', '\\', ':']) && name.ends_with(".safetensors")
}

fn weight_names(folder: &Path, selected: &str) -> Result<BTreeSet<String>> {
    let index = folder.join("model.safetensors.index.json");
    if selected == "model.safetensors.index.json" || index.is_file() {
        let document = read_json(&index)?;
        let map = document["weight_map"]
            .as_object()
            .context("Invalid Safetensors weight_map")?;
        let names = map
            .values()
            .map(|value| {
                value
                    .as_str()
                    .filter(|name| weight_name(name))
                    .map(str::to_owned)
                    .context("Invalid shard name")
            })
            .collect::<Result<BTreeSet<_>>>()?;
        if selected == "model.safetensors.index.json" || names.contains(selected) {
            ensure!(
                (1..=64).contains(&names.len()),
                "A model can contain up to 64 Safetensors shards"
            );
            return Ok(names);
        }
    }
    ensure!(
        weight_name(selected),
        "Choose a Safetensors file or model.safetensors.index.json"
    );
    ensure!(
        !selected.contains("-of-"),
        "Select model.safetensors.index.json for a sharded checkpoint"
    );
    Ok(BTreeSet::from([selected.to_owned()]))
}

fn f32_weight_bytes(path: &PathBuf) -> Result<u64> {
    let mut file = open_read_only(path)?;
    let mut length = [0; 8];
    file.read_exact(&mut length)?;
    let length = u64::from_le_bytes(length);
    ensure!(
        (2..=16 * 1024 * 1024).contains(&length)
            && length <= file.metadata()?.len().saturating_sub(8),
        "Invalid Safetensors header length"
    );
    let mut header = vec![0; length as usize];
    file.read_exact(&mut header)?;
    let header: Value = serde_json::from_slice(&header)?;
    let tensors = header
        .as_object()
        .context("Invalid Safetensors tensor table")?;
    let mut total = 0u64;
    for (name, info) in tensors {
        if name == "__metadata__" {
            continue;
        }
        let bytes_per_item = match info["dtype"].as_str() {
            Some("F32") => 4,
            Some("F16" | "BF16") => 2,
            _ => anyhow::bail!("This loader supports F16, BF16, and F32 model tensors"),
        };
        let offsets = info["data_offsets"]
            .as_array()
            .filter(|offsets| offsets.len() == 2)
            .context("Invalid Safetensors tensor offsets")?;
        let start = offsets[0].as_u64().context("Invalid tensor offset")?;
        let end = offsets[1].as_u64().context("Invalid tensor offset")?;
        let bytes = end
            .checked_sub(start)
            .context("Invalid tensor offset order")?;
        ensure!(
            bytes.is_multiple_of(bytes_per_item)
                && end <= file.metadata()?.len().saturating_sub(8 + length),
            "Truncated Safetensors tensor data"
        );
        total = total
            .checked_add(bytes / bytes_per_item * 4)
            .context("Model is too large")?;
    }
    ensure!(total != 0, "Safetensors file contains no model weights");
    Ok(total)
}
