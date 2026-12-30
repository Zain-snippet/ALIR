#![cfg(windows)]

use alir_runtime::{
    catalog::{DEFAULT_CONTEXT, DEFAULT_MODEL, estimated_memory},
    chat::{Finish, Generate, Message, Role},
    protocol::{Load, Placement},
    transport::{Session, SessionError},
};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[test]
#[ignore = "requires the local Qwen3 GGUF asset and an unelevated Windows terminal"]
fn qwen_model_streams_rejects_overflow_and_can_be_cancelled() {
    let path =
        std::path::PathBuf::from(std::env::var_os("ALIR_TEST_MODEL").expect("ALIR_TEST_MODEL"));
    let logical = std::thread::available_parallelism().unwrap().get();
    let memory_limit = std::env::var("ALIR_TEST_RAM_MIB")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(2560);
    assert!(memory_limit * 1024 * 1024 >= estimated_memory(DEFAULT_CONTEXT).unwrap());
    let (mut session, loaded) = Session::load(
        Path::new(env!("CARGO_BIN_EXE_alir-worker")),
        Load {
            model_id: DEFAULT_MODEL.into(),
            local_model: None,
            path,
            context: DEFAULT_CONTEXT,
            threads: logical.min(2) as u32,
            device: Placement::Cpu,
        },
        memory_limit * 1024 * 1024,
    )
    .unwrap();
    let load_ms = loaded.load_ms;
    assert!(loaded.stages.is_empty());
    let synth = |question: &str, max_tokens| Generate {
        messages: vec![Message {
            role: Role::User,
            content: question.to_string(),
        }],
        max_tokens,
        greedy: true,
        compact: false,
    };
    let cancel = AtomicBool::new(false);
    let mut output = String::new();
    let stats = session
        .generate(
            synth("What is 2 + 2? Answer with a single digit.", 24),
            &cancel,
            |text| {
                output.push_str(&text);
                true
            },
        )
        .unwrap();
    assert!(output.contains('4'), "{output:?}");
    assert!(stats.generated_tokens > 0 && stats.tokens_per_second > 0.0);
    println!(
        "model_load_ms={load_ms} first_token_ms={:?} tokens={} tokens_per_second={:.2} response={output:?}",
        stats.time_to_first_token_ms, stats.generated_tokens, stats.tokens_per_second
    );

    let overflow = session
        .generate(synth(&" test".repeat(1200), 24), &cancel, |_| true)
        .unwrap_err();
    assert!(
        matches!(overflow, SessionError::Request(message) if message.contains("Context limit"))
    );

    let longer_output = session
        .generate(
            synth("What is 2 + 2? Answer briefly.", 540),
            &cancel,
            |_| true,
        )
        .unwrap();
    assert!(longer_output.generated_tokens > 0);
    let mut compacted = synth("What is 2 + 2?", 96);
    compacted.compact = true;
    compacted.messages.splice(
        0..0,
        [
            Message {
                role: Role::User,
                content: " previous".repeat(1200),
            },
            Message {
                role: Role::Assistant,
                content: "Acknowledged.".into(),
            },
        ],
    );
    let stats = session.generate(compacted, &cancel, |_| true).unwrap();
    assert_eq!(stats.omitted_turns, 1);

    let stats = session
        .generate(
            synth(
                "List twenty countries and give one sentence about each.",
                96,
            ),
            &cancel,
            |_| {
                cancel.store(true, Ordering::Release);
                true
            },
        )
        .unwrap();
    assert_eq!(stats.finish, Finish::Cancelled);
    cancel.store(false, Ordering::Release);
    let stats = session
        .generate(synth("Say hello.", 8), &cancel, |_| true)
        .unwrap();
    assert!(stats.generated_tokens > 0);

    let stats = session
        .generate(
            synth("In three short sentences, explain how rain forms.", 32),
            &cancel,
            |_| true,
        )
        .unwrap();
    assert!(stats.generated_tokens >= 8);
    assert!(
        stats
            .peak_worker_commit_mib
            .is_some_and(|mib| mib <= memory_limit)
    );
    println!(
        "benchmark prompt_tokens={} generated_tokens={} ttft_ms={:?} elapsed_ms={} tokens_per_second={:.2} peak_worker_commit_mib={:?}",
        stats.prompt_tokens,
        stats.generated_tokens,
        stats.time_to_first_token_ms,
        stats.elapsed_ms,
        stats.tokens_per_second,
        stats.peak_worker_commit_mib
    );
}

#[test]
#[ignore = "requires a compatible local Qwen GGUF and an unelevated Windows terminal"]
fn imported_gguf_loads_and_generates_over_the_worker_pipe() {
    let path =
        std::path::PathBuf::from(std::env::var_os("ALIR_TEST_MODEL").expect("ALIR_TEST_MODEL"));
    let entry = alir_runtime::local_gguf::inspect(&path).unwrap();
    let context = DEFAULT_CONTEXT.min(entry.max_context());
    let budget = std::env::var("ALIR_TEST_RAM_MIB")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(2560)
        * 1024
        * 1024;
    assert!(entry.estimated_ram(context).unwrap() <= budget);
    assert!(entry.id.starts_with("local-") && !entry.split_supported);
    let (mut session, _) = Session::load(
        Path::new(env!("CARGO_BIN_EXE_alir-worker")),
        Load {
            model_id: entry.id.clone(),
            local_model: Some(entry),
            path,
            context,
            threads: std::thread::available_parallelism().unwrap().get().min(2) as u32,
            device: Placement::Cpu,
        },
        budget,
    )
    .unwrap();
    let mut reply = String::new();
    session
        .generate(
            Generate {
                messages: vec![Message {
                    role: Role::User,
                    content: "What is 2 + 2? Answer with a single digit.".into(),
                }],
                max_tokens: 32,
                greedy: true,
                compact: true,
            },
            &AtomicBool::new(false),
            |text| {
                reply.push_str(&text);
                true
            },
        )
        .unwrap();
    assert!(reply.contains('4'), "{reply:?}");
    println!("imported model reply: {reply}");
}

#[test]
#[ignore = "requires the local Qwen3 GGUF to compare full and split forward passes"]
fn two_layer_stages_match_single_backend_on_cpu() {
    use alir_runtime::{
        catalog::model,
        engine::{Model, Progress},
    };
    use candle_core::Device;
    let path = std::path::PathBuf::from(std::env::var_os("ALIR_TEST_MODEL").unwrap());
    let entry = model(DEFAULT_MODEL).unwrap();
    let run = |mut model: Model| {
        let mut output = String::new();
        let stats = model
            .generate(
                Generate {
                    messages: vec![Message {
                        role: Role::User,
                        content: "What is 2 + 2? Answer briefly.".into(),
                    }],
                    max_tokens: 24,
                    greedy: true,
                    compact: false,
                },
                |event| {
                    if let Progress::Text(text) = event {
                        output.push_str(&text);
                    }
                    Ok(true)
                },
            )
            .unwrap();
        (output, stats.generated_tokens)
    };
    let single = run(Model::load(&path, entry, Device::Cpu, DEFAULT_CONTEXT).unwrap());
    let split = run(Model::load_layered(
        &path,
        entry,
        &[(Device::Cpu, 14), (Device::Cpu, 14)],
        DEFAULT_CONTEXT,
    )
    .unwrap());
    assert!(split.0.contains('4'));
    assert_eq!(split, single);
}

#[cfg(feature = "cuda")]
#[test]
#[ignore = "requires a CUDA-enabled build, two physical NVIDIA adapters, and a local model"]
fn two_nvidia_adapters_run_the_same_model() {
    use alir_runtime::protocol::GpuBudget;
    let path = std::path::PathBuf::from(std::env::var_os("ALIR_TEST_MODEL").unwrap());
    let adapters = std::env::var("ALIR_TEST_CUDA_IDS")
        .unwrap()
        .split(',')
        .map(|id| GpuBudget {
            adapter_id: id.trim().to_string(),
            memory_bytes: 2048 * 1024 * 1024,
        })
        .collect::<Vec<_>>();
    assert_eq!(adapters.len(), 2);
    let (mut session, info) = Session::load(
        Path::new(env!("CARGO_BIN_EXE_alir-worker")),
        Load {
            model_id: DEFAULT_MODEL.into(),
            local_model: None,
            path,
            context: DEFAULT_CONTEXT,
            threads: 1,
            device: Placement::CudaSplit {
                adapters: adapters.clone(),
            },
        },
        2560 * 1024 * 1024,
    )
    .unwrap();
    assert_eq!(info.stages.len(), 2);
    assert_eq!(info.stages[0].adapter_id, adapters[0].adapter_id);
    assert_eq!(info.stages[1].adapter_id, adapters[1].adapter_id);
    assert_eq!(
        info.stages
            .iter()
            .map(|stage| stage.layer_count)
            .sum::<usize>(),
        28
    );
    let mut reply = String::new();
    session
        .generate(
            Generate {
                messages: vec![Message {
                    role: Role::User,
                    content: "What is 2 + 2? Answer briefly.".into(),
                }],
                max_tokens: 24,
                greedy: true,
                compact: false,
            },
            &AtomicBool::new(false),
            |text| {
                reply.push_str(&text);
                true
            },
        )
        .unwrap();
    assert!(reply.contains('4'), "{reply}");
}
