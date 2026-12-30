#![cfg(windows)]

use std::{io::ErrorKind, path::Path};

#[test]
fn checks_framed_ipc_over_real_named_pipe() {
    let worker = Path::new(env!("CARGO_BIN_EXE_alir-worker"));
    alir_runtime::transport::probe_worker(worker).unwrap();
}

#[test]
fn reports_missing_worker_without_crashing_caller() {
    let worker = Path::new(env!("CARGO_BIN_EXE_alir-worker")).with_file_name("no-alir-worker.exe");
    let error = alir_runtime::transport::probe_worker(&worker).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}
