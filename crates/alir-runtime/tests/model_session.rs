#![cfg(windows)]

use alir_runtime::{
    catalog::{DEFAULT_CONTEXT, estimated_memory},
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
    let (mut session, load_ms) = Session::load(
        Path::new(env!("CARGO_BIN_EXE_alir-worker")),
        Load {
            path,
            context: DEFAULT_CONTEXT,
            threads: logical.min(2) as u32,
            device: Placement::Cpu,
        },
        memory_limit * 1024 * 1024,
    )
    .unwrap();
    let synth = |question: &str, max_tokens| Generate {
        messages: vec![Message {
            role: Role::User,
            content: question.to_string(),
        }],
        max_tokens,
        greedy: true,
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
