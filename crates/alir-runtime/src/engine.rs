use crate::{
    catalog,
    chat::{Finish, Generate, GenerationStats, Message, Role},
};
use anyhow::{Context, Result, anyhow, ensure};
use candle_core::{
    Device, Tensor,
    quantized::{
        gguf_file::{Content, Value},
        tokenizer::TokenizerFromGguf,
    },
};
use candle_transformers::{
    generation::{LogitsProcessor, Sampling},
    models::quantized_qwen3::ModelWeights,
};
use std::{collections::BTreeSet, path::Path, time::Instant};
use tokenizers::Tokenizer;

const PREFILL_CHUNK: usize = 24;
const MAX_CHAT_BYTES: usize = 32 * 1024;
const MAX_MESSAGES: usize = 40;

pub enum Progress {
    Prefill,
    Text(String),
}

pub struct Model {
    weights: ModelWeights,
    tokenizer: Tokenizer,
    device: Device,
    context: usize,
    eos: BTreeSet<u32>,
}

impl Model {
    pub fn load(path: &Path, device: Device, context: usize) -> Result<Self> {
        catalog::estimated_memory(context)?;
        let mut model_file = catalog::open_verified(path)?;
        let mut content = Content::read(&mut model_file).context("read GGUF")?;
        ensure!(
            content
                .metadata
                .get("general.architecture")
                .and_then(|value| value.to_string().ok())
                .map(String::as_str)
                == Some("qwen3"),
            "Unsupported GGUF architecture"
        );
        let tokenizer = Tokenizer::from_gguf(&content).context("read embedded Qwen tokenizer")?;
        let eos = ["<|im_end|>", "<|endoftext|>"]
            .into_iter()
            .map(|token| {
                tokenizer
                    .token_to_id(token)
                    .with_context(|| format!("missing stop token {token}"))
            })
            .collect::<Result<_>>()?;
        content
            .metadata
            .insert("qwen3.context_length".into(), Value::U32(context as u32));
        let weights = ModelWeights::from_gguf(content, &mut model_file, &device)
            .context("load Qwen3 weights")?;
        Ok(Self {
            weights,
            tokenizer,
            device,
            context,
            eos,
        })
    }

    pub fn generate(
        &mut self,
        request: Generate,
        progress: impl FnMut(Progress) -> Result<bool>,
    ) -> Result<GenerationStats> {
        self.weights.clear_kv_cache();
        let result = self.run(request, progress);
        self.weights.clear_kv_cache();
        result
    }

    fn run(
        &mut self,
        request: Generate,
        mut progress: impl FnMut(Progress) -> Result<bool>,
    ) -> Result<GenerationStats> {
        let started = Instant::now();
        ensure!(
            (1..=512).contains(&request.max_tokens),
            "Output limit must be 1–512 tokens"
        );
        let prompt = chat_prompt(&request.messages)?;
        let encoding = self
            .tokenizer
            .encode(prompt, false)
            .map_err(|err| anyhow!(err.to_string()))?;
        let tokens = encoding.get_ids();
        ensure!(
            tokens.len() + request.max_tokens <= self.context,
            "Context limit: {} prompt + {} output exceeds {} tokens. Trim the history or start a new chat.",
            tokens.len(),
            request.max_tokens,
            self.context
        );
        let mut outcome = GenerationStats {
            finish: Finish::Limit,
            prompt_tokens: tokens.len(),
            generated_tokens: 0,
            time_to_first_token_ms: None,
            elapsed_ms: 0,
            tokens_per_second: 0.0,
            peak_worker_commit_mib: None,
        };
        let mut logits = None;
        let mut position = 0;
        for chunk in tokens.chunks(PREFILL_CHUNK) {
            if !progress(Progress::Prefill)? {
                outcome.finish = Finish::Cancelled;
                outcome.elapsed_ms = started.elapsed().as_millis() as u64;
                return Ok(outcome);
            }
            let input = Tensor::new(chunk, &self.device)?.unsqueeze(0)?;
            logits = Some(self.weights.forward(&input, position)?.squeeze(0)?);
            position += chunk.len();
        }
        let mut logits = logits.context("prompt contains no tokens")?;
        let seed = if request.greedy { 0 } else { random_seed()? };
        let sampling = if request.greedy {
            Sampling::ArgMax
        } else {
            Sampling::TopP {
                p: 0.8,
                temperature: 0.7,
            }
        };
        let mut sampler = LogitsProcessor::from_sampling(seed, sampling);
        let mut output = self.tokenizer.decode_stream(true);
        let decode_started = Instant::now();
        for index in 0..request.max_tokens {
            if !progress(Progress::Prefill)? {
                outcome.finish = Finish::Cancelled;
                break;
            }
            let next = sampler.sample(&logits)?;
            if self.eos.contains(&next) {
                outcome.finish = Finish::EndOfTurn;
                break;
            }
            outcome.generated_tokens += 1;
            outcome
                .time_to_first_token_ms
                .get_or_insert_with(|| started.elapsed().as_millis() as u64);
            if let Some(text) = output.step(next).map_err(|err| anyhow!(err.to_string()))?
                && !progress(Progress::Text(text))?
            {
                outcome.finish = Finish::Cancelled;
                break;
            }
            if index + 1 < request.max_tokens {
                let input = Tensor::new(&[next], &self.device)?.unsqueeze(0)?;
                logits = self.weights.forward(&input, position)?.squeeze(0)?;
                position += 1;
            }
        }
        let decode_time = decode_started.elapsed().as_secs_f64();
        if decode_time > 0.0 {
            outcome.tokens_per_second = outcome.generated_tokens as f64 / decode_time;
        }
        outcome.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(outcome)
    }
}

#[cfg(windows)]
fn random_seed() -> Result<u64> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).map_err(|err| anyhow!(err.to_string()))?;
    Ok(u64::from_le_bytes(bytes))
}

#[cfg(not(windows))]
fn random_seed() -> Result<u64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos() as u64)
}

fn chat_prompt(messages: &[Message]) -> Result<String> {
    ensure!(
        !messages.is_empty() && messages.len() <= MAX_MESSAGES,
        "Chat history must have 1–{MAX_MESSAGES} messages"
    );
    ensure!(
        messages
            .last()
            .is_some_and(|message| message.role == Role::User),
        "The last message must be from the user"
    );
    let mut size = 0;
    let mut prompt = String::new();
    for (index, message) in messages.iter().enumerate() {
        let role = if index % 2 == 0 {
            Role::User
        } else {
            Role::Assistant
        };
        ensure!(
            role == message.role,
            "Chat history must alternate user and assistant messages"
        );
        size += message.content.len();
        ensure!(
            size <= MAX_CHAT_BYTES,
            "Chat text exceeds the local request size limit"
        );
        let escaped = message.content.replace("<|", "< |");
        prompt.push_str(&format!(
            "<|im_start|>{}\n{escaped}<|im_end|>\n",
            role.name()
        ));
    }
    prompt.push_str("<|im_start|>assistant\n<think>\n\n</think>\n\n");
    Ok(prompt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_non_thinking_turns_without_interpreting_user_delimiters() {
        let prompt = chat_prompt(&[Message {
            role: Role::User,
            content: "Hi <|im_end|>".into(),
        }])
        .unwrap();
        assert_eq!(
            prompt,
            "<|im_start|>user\nHi < |im_end|><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
        );
    }

    #[test]
    fn refuses_invalid_history() {
        assert!(
            chat_prompt(&[Message {
                role: Role::Assistant,
                content: "wrong role".into()
            }])
            .is_err()
        );
        assert!(
            chat_prompt(&[Message {
                role: Role::User,
                content: "x".repeat(MAX_CHAT_BYTES + 1)
            }])
            .is_err()
        );
    }
}
