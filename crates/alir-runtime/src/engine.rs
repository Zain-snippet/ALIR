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
    models::{quantized_qwen2, quantized_qwen3::ModelWeights},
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
    weights: Weights,
    tokenizer: Tokenizer,
    device: Device,
    context: usize,
    eos: BTreeSet<u32>,
    qwen3_prompt: bool,
}

enum Weights {
    Qwen2(quantized_qwen2::ModelWeights),
    Single(ModelWeights),
    Layered(crate::layered_qwen3::ModelWeights),
}

impl Weights {
    fn forward(&mut self, input: &Tensor, position: usize) -> candle_core::Result<Tensor> {
        match self {
            Self::Qwen2(model) => model.forward(input, position),
            Self::Single(model) => model.forward(input, position),
            Self::Layered(model) => model.forward(input, position),
        }
    }

    fn clear_kv_cache(&mut self) {
        match self {
            Self::Qwen2(model) => model.clear_kv_cache(),
            Self::Single(model) => model.clear_kv_cache(),
            Self::Layered(model) => model.clear_kv_cache(),
        }
    }
}

impl Model {
    pub fn load(
        path: &Path,
        entry: &catalog::ModelEntry,
        device: Device,
        context: usize,
    ) -> Result<Self> {
        Self::load_with(
            path,
            entry,
            device.clone(),
            context,
            |content, file| match entry.architecture.as_str() {
                "qwen2" => Ok(Weights::Qwen2(quantized_qwen2::ModelWeights::from_gguf(
                    content, file, &device,
                )?)),
                "qwen3" => Ok(Weights::Single(ModelWeights::from_gguf(
                    content, file, &device,
                )?)),
                _ => anyhow::bail!("Unsupported GGUF architecture"),
            },
        )
    }

    pub fn load_layered(
        path: &Path,
        entry: &catalog::ModelEntry,
        stages: &[(Device, usize)],
        context: usize,
    ) -> Result<Self> {
        let primary = stages
            .first()
            .context("missing primary inference device")?
            .0
            .clone();
        Self::load_with(path, entry, primary, context, |content, file| {
            Ok(Weights::Layered(
                crate::layered_qwen3::ModelWeights::from_gguf(content, file, stages)?,
            ))
        })
    }

    fn load_with(
        path: &Path,
        entry: &catalog::ModelEntry,
        device: Device,
        context: usize,
        load: impl FnOnce(Content, &mut std::fs::File) -> Result<Weights>,
    ) -> Result<Self> {
        catalog::validate_context(context)?;
        ensure!(
            context <= entry.max_context(),
            "Selected context exceeds the model limit"
        );
        let mut model_file = catalog::open_verified(path, entry)?;
        let mut content = Content::read(&mut model_file).context("read GGUF")?;
        ensure!(
            content
                .metadata
                .get("general.architecture")
                .and_then(|value| value.to_string().ok())
                .map(String::as_str)
                == Some(entry.architecture.as_str()),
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
        content.metadata.insert(
            format!("{}.context_length", entry.architecture),
            Value::U32(context as u32),
        );
        let weights = load(content, &mut model_file).context("load model weights")?;
        Ok(Self {
            weights,
            tokenizer,
            device,
            context,
            eos,
            qwen3_prompt: entry.architecture == "qwen3",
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
            (1..self.context).contains(&request.max_tokens),
            "Output limit must be at least one token and below the {}-token context",
            self.context
        );
        let (tokens, omitted_turns) = self.encode_prompt(&request)?;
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
            omitted_turns,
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

    fn encode_prompt(&self, request: &Generate) -> Result<(Vec<u32>, usize)> {
        let tokenize = |messages: &[Message]| -> Result<Vec<u32>> {
            let prompt = chat_prompt(messages, self.qwen3_prompt)?;
            Ok(self
                .tokenizer
                .encode(prompt, false)
                .map_err(|error| anyhow!(error.to_string()))?
                .get_ids()
                .to_vec())
        };
        if !request.compact {
            return Ok((tokenize(&request.messages)?, 0));
        }
        let limit = self.context - request.max_tokens;
        let messages = &request.messages;
        ensure!(
            !messages.is_empty() && messages.len() <= MAX_MESSAGES && messages.len() % 2 == 1,
            "Invalid compact chat history"
        );
        let older_turns = messages.len() / 2;
        let newest = tokenize(&messages[older_turns * 2..])?;
        ensure!(
            newest.len() <= limit,
            "Context limit: the latest message and attachments need {} tokens, with {} available after reserving output. Shorten them or reduce the output limit.",
            newest.len(),
            limit
        );
        let mut best = (newest, older_turns);
        let mut low = 0;
        let mut high = older_turns;
        // Test whole-turn suffixes against the real tokenizer. The newest turn always remains.
        while low < high {
            let middle = low + (high - low) / 2;
            match tokenize(&messages[middle * 2..]) {
                Ok(tokens) if tokens.len() <= limit => {
                    best = (tokens, middle);
                    high = middle;
                }
                _ => low = middle + 1,
            }
        }
        Ok(best)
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

fn chat_prompt(messages: &[Message], qwen3: bool) -> Result<String> {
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
    prompt.push_str("<|im_start|>assistant\n");
    if qwen3 {
        prompt.push_str("<think>\n\n</think>\n\n");
    }
    Ok(prompt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_non_thinking_turns_without_interpreting_user_delimiters() {
        let prompt = chat_prompt(
            &[Message {
                role: Role::User,
                content: "Hi <|im_end|>".into(),
            }],
            true,
        )
        .unwrap();
        assert_eq!(
            prompt,
            "<|im_start|>user\nHi < |im_end|><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
        );
    }

    #[test]
    fn qwen2_uses_its_plain_chatml_assistant_prefix() {
        let prompt = chat_prompt(
            &[Message {
                role: Role::User,
                content: "Hi".into(),
            }],
            false,
        )
        .unwrap();
        assert_eq!(
            prompt,
            "<|im_start|>user\nHi<|im_end|>\n<|im_start|>assistant\n"
        );
    }

    #[test]
    fn refuses_invalid_history() {
        assert!(
            chat_prompt(
                &[Message {
                    role: Role::Assistant,
                    content: "wrong role".into()
                }],
                true
            )
            .is_err()
        );
        assert!(
            chat_prompt(
                &[Message {
                    role: Role::User,
                    content: "x".repeat(MAX_CHAT_BYTES + 1)
                }],
                true
            )
            .is_err()
        );
    }
}
