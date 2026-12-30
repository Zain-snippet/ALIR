use crate::catalog::{self, ChatFormat, LocalGeometry, ModelAsset, ModelEntry, WeightFormat};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const METADATA_LIMIT: u64 = 128 * 1024 * 1024;
const ARCHITECTURES: [&str; 5] = ["qwen2", "qwen3", "llama", "mistral", "gemma3"];

pub fn inspect(path: &Path) -> Result<ModelEntry> {
    ensure!(
        path.extension()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case("gguf")),
        "Choose a single .gguf model file."
    );
    let mut file = catalog::open_read_only(path).context("Could not open the model file")?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "The model path must point to a file");
    let model_bytes = metadata.len();
    let mut reader = Header {
        input: BufReader::new(&mut file),
        limit: model_bytes.min(METADATA_LIMIT),
    };
    let (strings, numbers) = reader
        .metadata()
        .context("Could not read the GGUF metadata")?;
    let architecture = strings
        .get("general.architecture")
        .context("GGUF is missing its model architecture")?;
    ensure!(
        ARCHITECTURES.contains(&architecture.as_str()),
        "This GGUF architecture is unsupported ({architecture}). Choose Qwen2, dense Qwen3, Llama, Mistral, or Gemma 3 text weights."
    );
    ensure!(
        numbers.get("split.count").copied().unwrap_or(1) == 1,
        "Choose an unsplit GGUF file"
    );
    let embedded_bpe = strings
        .get("tokenizer.ggml.model")
        .is_some_and(|name| name == "gpt2");
    let mut assets = Vec::new();
    let tokenizer = path.with_file_name("tokenizer.json");
    if !embedded_bpe || tokenizer.is_file() {
        ensure!(
            tokenizer.is_file(),
            "Place the matching tokenizer.json beside this GGUF. Its embedded tokenizer is not supported by the current Candle build."
        );
        assets.push(ModelAsset::inspect(
            &tokenizer,
            "tokenizer.json".into(),
            48 * 1024 * 1024,
        )?);
    }

    let required = |key: &str| {
        numbers
            .get(key)
            .copied()
            .with_context(|| format!("GGUF is missing {key}"))
    };
    let geometry = |key: &str| required(&format!("{architecture}.{key}"));
    let embedding_length = geometry("embedding_length")?;
    let layers = usize::try_from(geometry("block_count")?)?;
    let heads = geometry("attention.head_count")?;
    let kv_heads = geometry("attention.head_count_kv")?;
    let max_context = usize::try_from(geometry("context_length")?)?;
    let vocab = required("tokenizer.ggml.tokens")?;
    ensure!(
        (1..=65_536).contains(&embedding_length)
            && (1..=1024).contains(&layers)
            && (1..=1024).contains(&heads)
            && (1..=heads).contains(&kv_heads)
            && heads.is_multiple_of(kv_heads)
            && max_context >= 256
            && (1..=2_000_000).contains(&vocab),
        "The GGUF model dimensions are invalid"
    );
    let head_width = if matches!(architecture.as_str(), "qwen3" | "gemma3") {
        geometry("attention.key_length")?
    } else {
        ensure!(
            embedding_length.is_multiple_of(heads),
            "Invalid Qwen2 attention dimensions"
        );
        embedding_length / heads
    };
    ensure!(
        (1..=1024).contains(&head_width),
        "Invalid attention head width"
    );
    let file_name = path
        .file_name()
        .context("Missing model file name")?
        .to_string_lossy()
        .into_owned();
    let name = path
        .file_stem()
        .context("Missing model name")?
        .to_string_lossy()
        .into_owned();
    let mistral = architecture == "mistral"
        || ["general.name", "general.basename"]
            .iter()
            .filter_map(|key| strings.get(*key))
            .any(|value| value.to_ascii_lowercase().contains("mistral"))
        || name.to_ascii_lowercase().contains("mistral");
    let chat = match architecture.as_str() {
        "qwen2" => ChatFormat::Qwen2,
        "qwen3" => ChatFormat::Qwen3,
        "gemma3" => ChatFormat::Gemma,
        _ if mistral => ChatFormat::Mistral,
        _ if embedded_bpe => ChatFormat::Llama3,
        _ => ChatFormat::Llama2,
    };
    let sha256 = catalog::fingerprint(&mut file, model_bytes)?;
    Ok(ModelEntry {
        id: format!("local-{sha256}"),
        name,
        file_name,
        model_bytes,
        sha256,
        architecture: architecture.clone(),
        quantization: file_type(numbers.get("general.file_type").copied()),
        download_url: String::new(),
        embedding_length,
        layers,
        split_supported: false,
        local: Some(LocalGeometry {
            vocab,
            kv_width: kv_heads * head_width,
            max_context,
            chat: Some(chat),
            format: WeightFormat::Gguf,
            assets,
            dense_f32_bytes: None,
        }),
    })
}

fn file_type(kind: Option<u64>) -> String {
    match kind {
        Some(0) => "F32",
        Some(1) => "F16",
        Some(2) => "Q4_0",
        Some(3) => "Q4_1",
        Some(7) => "Q8_0",
        Some(8) => "Q5_0",
        Some(9) => "Q5_1",
        Some(10) => "Q2_K",
        Some(11) => "Q3_K_S",
        Some(12) => "Q3_K_M",
        Some(13) => "Q3_K_L",
        Some(14) => "Q4_K_S",
        Some(15) => "Q4_K_M",
        Some(16) => "Q5_K_S",
        Some(17) => "Q5_K_M",
        Some(18) => "Q6_K",
        Some(32) => "BF16",
        _ => "GGUF",
    }
    .into()
}

struct Header<R> {
    input: R,
    limit: u64,
}

impl<R: Read + Seek> Header<R> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.input.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn number(&mut self, kind: u32) -> Result<u64> {
        Ok(match kind {
            0 => u8::from_le_bytes(self.bytes()?).into(),
            2 => u16::from_le_bytes(self.bytes()?).into(),
            4 => u32::from_le_bytes(self.bytes()?).into(),
            10 => u64::from_le_bytes(self.bytes()?),
            _ => bail!("Unsupported GGUF integer type"),
        })
    }

    fn skip(&mut self, bytes: u64) -> Result<()> {
        let remaining = self.limit.saturating_sub(self.input.stream_position()?);
        ensure!(
            bytes <= remaining,
            "GGUF metadata exceeds its size limit or is truncated"
        );
        self.input.seek(SeekFrom::Current(i64::try_from(bytes)?))?;
        Ok(())
    }

    fn string(&mut self) -> Result<String> {
        let size = self.number(10)?;
        ensure!(
            size <= 1024,
            "GGUF metadata key or selected value is too long"
        );
        let mut bytes = vec![0; size as usize];
        self.input.read_exact(&mut bytes)?;
        Ok(String::from_utf8(bytes)?)
    }

    fn skip_values(&mut self, kind: u32, count: u64) -> Result<()> {
        let width = match kind {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => {
                for _ in 0..count {
                    let size = self.number(10)?;
                    self.skip(size)?;
                }
                return Ok(());
            }
            _ => bail!("Unsupported GGUF metadata value"),
        };
        self.skip(count * width)
    }

    fn metadata(&mut self) -> Result<(BTreeMap<String, String>, BTreeMap<String, u64>)> {
        ensure!(&self.bytes::<4>()? == b"GGUF", "Missing GGUF header");
        ensure!(
            matches!(self.number(4)?, 2 | 3),
            "ALIR requires little-endian GGUF version 2 or 3"
        );
        ensure!(
            (1..=100_000).contains(&self.number(10)?),
            "Invalid GGUF tensor count"
        );
        let count = self.number(10)?;
        ensure!((1..=4096).contains(&count), "Invalid GGUF metadata count");
        let mut strings = BTreeMap::new();
        let mut numbers = BTreeMap::new();
        for _ in 0..count {
            let key = self.string()?;
            let kind = self.number(4)? as u32;
            match kind {
                8 if matches!(
                    key.as_str(),
                    "general.architecture"
                        | "general.name"
                        | "general.basename"
                        | "tokenizer.ggml.model"
                ) =>
                {
                    ensure!(
                        strings.insert(key, self.string()?).is_none(),
                        "Duplicate GGUF metadata key"
                    );
                }
                9 => {
                    let element = self.number(4)? as u32;
                    let count = self.number(10)?;
                    ensure!(count <= 2_000_000, "GGUF metadata array is too large");
                    if key == "tokenizer.ggml.tokens" {
                        ensure!(
                            element == 8 && numbers.insert(key, count).is_none(),
                            "Invalid GGUF tokenizer tokens"
                        );
                    }
                    self.skip_values(element, count)?;
                }
                0 | 2 | 4 | 10 => {
                    ensure!(
                        numbers.insert(key, self.number(kind)?).is_none(),
                        "Duplicate GGUF metadata key"
                    );
                }
                _ => self.skip_values(kind, 1)?,
            }
            ensure!(
                self.input.stream_position()? <= self.limit,
                "GGUF metadata exceeds its size limit"
            );
        }
        Ok((strings, numbers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn refuses_unsupported_extension_and_truncated_metadata() {
        let error = inspect(Path::new("model.safetensors")).unwrap_err();
        assert!(error.to_string().contains(".gguf"));

        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend(1_u64.to_le_bytes());
        bytes.extend(1_u64.to_le_bytes());
        let key = b"tokenizer.ggml.tokens";
        bytes.extend((key.len() as u64).to_le_bytes());
        bytes.extend(key);
        bytes.extend(9_u32.to_le_bytes());
        bytes.extend(8_u32.to_le_bytes());
        bytes.extend(1_u64.to_le_bytes());
        bytes.extend(500_u64.to_le_bytes());
        let mut reader = Header {
            limit: bytes.len() as u64,
            input: Cursor::new(bytes),
        };
        assert!(
            reader
                .metadata()
                .unwrap_err()
                .to_string()
                .contains("truncated")
        );
    }
}
