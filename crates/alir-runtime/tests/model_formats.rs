#![cfg(windows)]

use alir_runtime::{
    chat::{Generate, Message, Role},
    engine::{Model, Progress},
    local_gguf, local_weights,
};
use candle_core::{
    DType, Device, Tensor,
    quantized::{
        GgmlDType, QTensor,
        gguf_file::{self, Value},
    },
    safetensors,
};
use serde_json::json;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use tokenizers::{
    AddedToken, Tokenizer, models::wordlevel::WordLevel, pre_tokenizers::whitespace::Whitespace,
};

const VOCAB: &[&str] = &[
    "[UNK]",
    "<s>",
    "</s>",
    "<bos>",
    "<eos>",
    "<start_of_turn>",
    "<end_of_turn>",
    "hello",
    "sample",
];
const WIDTH: usize = 32;
const HEAD: usize = 8;
const KV: usize = 16;
const FF: usize = 64;

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let folder =
            std::env::temp_dir().join(format!("alir-formats-{name}-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let vocab = VOCAB
            .iter()
            .enumerate()
            .map(|(index, token)| (token.to_string(), index as u32))
            .collect();
        let model = WordLevel::builder()
            .vocab(vocab)
            .unk_token("[UNK]".into())
            .build()
            .unwrap();
        let mut tokenizer = Tokenizer::new(model);
        tokenizer.with_pre_tokenizer(Some(Whitespace));
        let specials: Vec<_> = VOCAB[..7]
            .iter()
            .map(|token| AddedToken::from(*token, true))
            .collect();
        tokenizer.add_special_tokens(specials).unwrap();
        tokenizer
            .save(folder.join("tokenizer.json"), false)
            .unwrap();
        Self(folder)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(files) = fs::read_dir(&self.0) {
            for file in files.flatten() {
                let _ = fs::remove_file(file.path());
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn zero(shape: impl Into<candle_core::Shape>) -> Tensor {
    Tensor::zeros(shape, DType::F32, &Device::Cpu).unwrap()
}

fn one(shape: impl Into<candle_core::Shape>) -> Tensor {
    Tensor::ones(shape, DType::F32, &Device::Cpu).unwrap()
}

fn logits() -> Tensor {
    let mut data = vec![0.0f32; VOCAB.len() * WIDTH];
    data[(VOCAB.len() - 1) * WIDTH..].fill(1.0);
    Tensor::from_vec(data, (VOCAB.len(), WIDTH), &Device::Cpu).unwrap()
}

fn assert_inference(path: &Path, entry: &alir_runtime::catalog::ModelEntry) {
    let mut model = Model::load(path, entry, Device::Cpu, 256).unwrap();
    for _ in 0..2 {
        let mut reply = String::new();
        let result = model
            .generate(
                Generate {
                    messages: vec![Message {
                        role: Role::User,
                        content: "hello ".repeat(30),
                    }],
                    max_tokens: 2,
                    greedy: true,
                    compact: true,
                },
                |progress| {
                    if let Progress::Text(partial) = progress {
                        reply.push_str(&partial);
                    }
                    Ok(true)
                },
            )
            .unwrap();
        assert_eq!(result.generated_tokens, 2);
        assert!(reply.contains("sample"), "{reply:?}");
    }
}

#[test]
fn llama_mistral_and_gemma_safetensors_generate() {
    let fixture = Fixture::new("dense");
    let embedding = HashMap::from([("model.embed_tokens.weight", one((VOCAB.len(), WIDTH)))]);
    let rest = HashMap::from([
        ("model.norm.weight", one(WIDTH)),
        ("model.layers.0.input_layernorm.weight", one(WIDTH)),
        ("model.layers.0.post_attention_layernorm.weight", one(WIDTH)),
        (
            "model.layers.0.self_attn.q_proj.weight",
            zero((WIDTH, WIDTH)),
        ),
        ("model.layers.0.self_attn.k_proj.weight", zero((KV, WIDTH))),
        ("model.layers.0.self_attn.v_proj.weight", zero((KV, WIDTH))),
        (
            "model.layers.0.self_attn.o_proj.weight",
            zero((WIDTH, WIDTH)),
        ),
        ("model.layers.0.mlp.gate_proj.weight", zero((FF, WIDTH))),
        ("model.layers.0.mlp.up_proj.weight", zero((FF, WIDTH))),
        ("model.layers.0.mlp.down_proj.weight", zero((WIDTH, FF))),
        ("lm_head.weight", logits()),
    ]);
    let first = "model-00001-of-00002.safetensors";
    let second = "model-00002-of-00002.safetensors";
    safetensors::save(&embedding, fixture.0.join(first)).unwrap();
    safetensors::save(&rest, fixture.0.join(second)).unwrap();
    let weight_map: HashMap<_, _> = embedding
        .keys()
        .map(|name| (*name, first))
        .chain(rest.keys().map(|name| (*name, second)))
        .collect();
    let index = fixture.0.join("model.safetensors.index.json");
    fs::write(&index, json!({"weight_map": weight_map}).to_string()).unwrap();
    for architecture in ["llama", "mistral"] {
        let config = json!({
            "model_type": architecture, "hidden_size": WIDTH, "intermediate_size": FF,
            "vocab_size": VOCAB.len(), "num_hidden_layers": 1, "num_attention_heads": 4,
            "num_key_value_heads": 2, "max_position_embeddings": 256, "rms_norm_eps": 1e-5,
            "rope_theta": 10000.0, "eos_token_id": 2, "bos_token_id": 1
        });
        fs::write(fixture.0.join("config.json"), config.to_string()).unwrap();
        let model = local_weights::inspect(&index).unwrap();
        assert_inference(&index, &model);
        // The same import also accepts a shard selected through the file picker.
        assert_eq!(
            local_weights::inspect(&fixture.0.join(first)).unwrap().id,
            model.id
        );
    }
    let mut gemma = rest;
    gemma.remove("lm_head.weight");
    gemma.extend([
        (
            "model.embed_tokens.weight",
            (one((VOCAB.len(), WIDTH)) + logits()).unwrap(),
        ),
        (
            "model.layers.0.pre_feedforward_layernorm.weight",
            one(WIDTH),
        ),
        (
            "model.layers.0.post_feedforward_layernorm.weight",
            one(WIDTH),
        ),
        ("model.layers.0.self_attn.q_norm.weight", one(HEAD)),
        ("model.layers.0.self_attn.k_norm.weight", one(HEAD)),
    ]);
    let checkpoint = fixture.0.join("gemma.safetensors");
    safetensors::save(&gemma, &checkpoint).unwrap();
    for architecture in ["gemma", "gemma2", "gemma3_text"] {
        let config = json!({
            "model_type": architecture, "hidden_size": WIDTH, "intermediate_size": FF,
            "vocab_size": VOCAB.len(), "num_hidden_layers": 1, "num_attention_heads": 4,
            "head_dim": HEAD, "num_key_value_heads": 2, "max_position_embeddings": 256,
            "rms_norm_eps": 1e-5, "rope_theta": 10000.0, "rope_local_base_freq": 10000.0,
            "eos_token_id": 4, "attention_bias": false, "hidden_activation": "gelu_pytorch_tanh",
            "query_pre_attn_scalar": HEAD, "sliding_window": 64, "sliding_window_pattern": 2
        });
        fs::write(fixture.0.join("config.json"), config.to_string()).unwrap();
        assert_inference(&checkpoint, &local_weights::inspect(&checkpoint).unwrap());
    }
}

#[test]
fn llama_mistral_and_gemma_gguf_use_sidecar_tokenizer_and_generate() {
    let fixture = Fixture::new("gguf");
    for architecture in ["llama", "mistral", "gemma3"] {
        let mut metadata = vec![
            (
                "general.architecture".into(),
                Value::String(architecture.into()),
            ),
            ("tokenizer.ggml.model".into(), Value::String("llama".into())),
            (
                "tokenizer.ggml.tokens".into(),
                Value::Array(
                    VOCAB
                        .iter()
                        .map(|token| Value::String((*token).into()))
                        .collect(),
                ),
            ),
            (
                "tokenizer.ggml.bos_token_id".into(),
                Value::U32(if architecture == "gemma3" { 3 } else { 1 }),
            ),
            (
                "tokenizer.ggml.eos_token_id".into(),
                Value::U32(if architecture == "gemma3" { 4 } else { 2 }),
            ),
            (
                format!("{architecture}.attention.layer_norm_rms_epsilon"),
                Value::F32(1e-5),
            ),
            (
                format!("{architecture}.rope.freq_base"),
                Value::F32(10000.0),
            ),
        ];
        for (key, value) in [
            ("block_count", 1),
            ("context_length", 256),
            ("embedding_length", WIDTH as u32),
            ("attention.head_count", 4),
            ("attention.head_count_kv", 2),
            ("attention.key_length", HEAD as u32),
            ("attention.value_length", HEAD as u32),
            ("attention.sliding_window", 24),
            ("rope.dimension_count", HEAD as u32),
        ] {
            metadata.push((format!("{architecture}.{key}"), Value::U32(value)));
        }
        let mut tensors = vec![
            ("token_embd.weight", one((VOCAB.len(), WIDTH))),
            ("output_norm.weight", one(WIDTH)),
            ("output.weight", logits()),
            ("blk.0.attn_q.weight", zero((WIDTH, WIDTH))),
            ("blk.0.attn_k.weight", zero((KV, WIDTH))),
            ("blk.0.attn_v.weight", zero((KV, WIDTH))),
            ("blk.0.attn_output.weight", zero((WIDTH, WIDTH))),
            ("blk.0.attn_norm.weight", one(WIDTH)),
            ("blk.0.ffn_norm.weight", one(WIDTH)),
            ("blk.0.ffn_gate.weight", zero((FF, WIDTH))),
            ("blk.0.ffn_up.weight", zero((FF, WIDTH))),
            ("blk.0.ffn_down.weight", zero((WIDTH, FF))),
        ];
        if architecture == "gemma3" {
            tensors.extend([
                ("blk.0.attn_q_norm.weight", one(HEAD)),
                ("blk.0.attn_k_norm.weight", one(HEAD)),
                ("blk.0.post_attention_norm.weight", one(WIDTH)),
                ("blk.0.post_ffw_norm.weight", one(WIDTH)),
            ]);
        }
        let tensors: Vec<_> = tensors
            .into_iter()
            .map(|(name, tensor)| (name, QTensor::quantize(&tensor, GgmlDType::F32).unwrap()))
            .collect();
        let path = fixture.0.join(format!("{architecture}.gguf"));
        gguf_file::write(
            &mut fs::File::create(&path).unwrap(),
            &metadata
                .iter()
                .map(|(key, value)| (key.as_str(), value))
                .collect::<Vec<_>>(),
            &tensors
                .iter()
                .map(|(key, value)| (*key, value))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let entry = local_gguf::inspect(&path).unwrap();
        assert_inference(&path, &entry);
    }
}
