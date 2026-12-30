use crate::inference::{Core, Inference};
use alir_runtime::catalog::{ModelEntry, model, open_verified};
use std::{
    fs::{self, OpenOptions},
    io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::Ordering,
    thread,
    time::Duration,
};
use tauri::State;

pub fn managed_path(core: &Core, model: &ModelEntry) -> PathBuf {
    core.data_dir.join("models").join(&model.file_name)
}

#[tauri::command]
pub async fn download_catalog_model(
    inference: State<'_, Inference>,
    consent: bool,
    model_id: String,
) -> Result<String, String> {
    if !consent {
        return Err("Confirm the model download first".into());
    }
    let model = model(&model_id).map_err(|error| error.to_string())?;
    let core = inference.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        download(&core, model).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn download(core: &Core, model: &ModelEntry) -> io::Result<String> {
    let _download = core
        .download
        .try_lock()
        .map_err(|_| io::Error::other("A download is already in progress"))?;
    require_online(core)?;
    let destination = managed_path(core, model);
    if destination.is_file() && open_verified(&destination, model).is_ok() {
        return Ok(destination.to_string_lossy().into_owned());
    }
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("Model directory unavailable"))?;
    fs::create_dir_all(parent)?;
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    let temporary =
        destination.with_extension(format!("{:016x}.partial", u64::from_le_bytes(random)));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    drop(file);
    let result = (|| {
        download_to(core, &temporary, model)?;
        let file = open_verified(&temporary, model).map_err(io::Error::other)?;
        drop(file);
        require_online(core)?;
        fs::rename(&temporary, &destination)?;
        Ok(destination.to_string_lossy().into_owned())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn require_online(core: &Core) -> io::Result<()> {
    if core.offline.load(Ordering::Acquire) {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Offline mode blocks model downloads",
        ))
    } else {
        Ok(())
    }
}

struct Download(Child);

impl Drop for Download {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn download_to(core: &Core, temporary: &Path, model: &ModelEntry) -> io::Result<()> {
    let windows = std::env::var_os("SystemRoot")
        .ok_or_else(|| io::Error::other("Windows system directory unavailable"))?;
    let curl = PathBuf::from(windows).join("System32/curl.exe");
    require_online(core)?;
    let mut transfer = Download(
        Command::new(curl)
            .args([
                "-q",
                "--fail",
                "--silent",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "20",
                "--max-time",
                "900",
                "--max-redirs",
                "5",
                "--max-filesize",
            ])
            .arg(model.model_bytes.to_string())
            .arg("--output")
            .arg(temporary)
            .arg(&model.download_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .spawn()?,
    );
    loop {
        require_online(core)?;
        if fs::metadata(temporary)?.len() > model.model_bytes {
            return Err(io::Error::other("Download exceeds the catalog file size"));
        }
        if let Some(status) = transfer.0.try_wait()? {
            if status.success() {
                return Ok(());
            }
            return Err(io::Error::other(format!(
                "Model download failed ({status})"
            )));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[tauri::command]
pub fn remove_catalog_model(
    inference: State<'_, Inference>,
    consent: bool,
    model_id: String,
) -> Result<(), String> {
    if !consent {
        return Err("Confirm removal of the managed copy".into());
    }
    let _download = inference
        .0
        .download
        .try_lock()
        .map_err(|_| "A model download is in progress")?;
    let session = inference.lock_session()?;
    if session.is_some() {
        return Err("Unload the model before removing its managed copy".into());
    }
    let path = managed_path(
        &inference.0,
        model(&model_id).map_err(|error| error.to_string())?,
    );
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_mode_refuses_network_before_creating_model_directory() {
        let mut suffix = [0u8; 8];
        getrandom::fill(&mut suffix).unwrap();
        let data =
            std::env::temp_dir().join(format!("alir-offline-{:x}", u64::from_le_bytes(suffix)));
        let inference = Inference::open(&data);
        assert_eq!(
            download(
                &inference.0,
                model(alir_runtime::catalog::DEFAULT_MODEL).unwrap()
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(!data.exists());
    }
}
