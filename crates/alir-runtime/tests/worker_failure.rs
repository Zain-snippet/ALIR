#[cfg(windows)]
use std::{
    fs::OpenOptions,
    io::{self, ErrorKind},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};

#[cfg(windows)]
fn run() -> io::Result<()> {
    if let Some(pipe_name) = std::env::args()
        .nth(1)
        .filter(|name| name.starts_with(r"\\.\pipe\alir-"))
    {
        // The crash test exits before connecting. The hang test connects without responding.
        if std::env::current_exe()?
            .file_stem()
            .is_some_and(|name| name == "alir-crash-fixture")
        {
            return Err(io::Error::other("injected worker exit"));
        }
        let _pipe = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
            .open(pipe_name)?;
        thread::sleep(Duration::from_secs(30));
        return Ok(());
    }

    let executable = std::env::current_exe()?;
    let fixture = executable.with_file_name("alir-crash-fixture.exe");
    std::fs::copy(&executable, &fixture)?;
    let crash = alir_runtime::transport::probe_worker(&fixture);
    std::fs::remove_file(fixture)?;
    let crash = crash.expect_err("worker exit should fail the probe");
    assert!(crash.to_string().contains("worker exited"), "{crash}");
    test_connected_hang(&executable);
    Ok(())
}

#[cfg(windows)]
fn test_connected_hang(executable: &Path) {
    let started = Instant::now();
    let timeout = alir_runtime::transport::probe_worker(executable)
        .expect_err("nonresponding worker should fail the probe");
    assert_eq!(timeout.kind(), ErrorKind::TimedOut);
    assert!(
        started.elapsed() < Duration::from_secs(25),
        "hung worker was left running"
    );
}

#[cfg(windows)]
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {}
