use crate::inference::{Core, Inference};
use alir_runtime::{catalog::ModelEntry, local_gguf, local_weights};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
};
use tauri::{State, WebviewWindow};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_FILEMUSTEXIST,
            OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
    },
    core::{PCWSTR, PWSTR, w},
};

const MAX_REGISTRY_BYTES: u64 = 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u8,
    models: Vec<Imported>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Imported {
    pub path: PathBuf,
    pub entry: ModelEntry,
}

fn path(core: &Core) -> PathBuf {
    core.data_dir.join("imported-models-v2.json")
}

pub fn entries(core: &Core) -> Result<Vec<Imported>, String> {
    let current = path(core);
    let file = match File::open(&current).or_else(|error| {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error);
        }
        File::open(core.data_dir.join("imported-models.json"))
    }) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("Could not open the local model library. {error}")),
    };
    let mut bytes = Vec::new();
    file.take(MAX_REGISTRY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_REGISTRY_BYTES {
        return Err("The local model library exceeds its size limit.".into());
    }
    let registry: Registry = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Could not read the local model library. {error}"))?;
    if registry.version != 1 {
        return Err("Unsupported local model library version.".into());
    }
    Ok(registry.models)
}

fn save(core: &Core, models: Vec<Imported>) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(&Registry { version: 1, models }).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_REGISTRY_BYTES {
        return Err("The local model library is full. Remove a listing first.".into());
    }
    std::fs::create_dir_all(&core.data_dir).map_err(|error| error.to_string())?;
    crate::resources::write_atomic(&path(core), &bytes).map_err(|error| error.to_string())
}

fn import(core: &Core, path: PathBuf) -> Result<String, String> {
    let on_drive = |path: &Path| {
        matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            && path.is_absolute()
    };
    if !on_drive(&path) {
        return Err("Choose a model file on a local drive.".into());
    }
    let resolved = path.canonicalize().map_err(|error| error.to_string())?;
    if !on_drive(&resolved) {
        return Err("Choose a model file on a local drive.".into());
    }
    let entry = if path
        .extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("gguf"))
    {
        local_gguf::inspect(&resolved)
    } else {
        local_weights::inspect(&resolved)
    }
    .map_err(|error| format!("{error:#}"))?;
    let id = entry.id.clone();
    let _write = core
        .model_imports
        .lock()
        .map_err(|error| error.to_string())?;
    let mut models = entries(core)?;
    models.retain(|model| model.entry.id != id && model.path != path);
    models.push(Imported { path, entry });
    save(core, models)?;
    Ok(id)
}

fn choose_model(owner: usize) -> Result<Option<PathBuf>, String> {
    let filter: Vec<u16> =
        "Local model files\0*.gguf;*.safetensors;model.safetensors.index.json\0All files\0*.*\0\0"
            .encode_utf16()
            .collect();
    let mut buffer = vec![0_u16; 32_768];
    let mut options = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrTitle: w!("Add a local model"),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    // The dialog uses the owner handle and borrows the two UTF-16 buffers until it returns.
    if !unsafe { GetOpenFileNameW(&mut options) }.as_bool() {
        let error = unsafe { CommDlgExtendedError() }.0;
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("Could not open the model picker ({error})."))
        };
    }
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .ok_or("Invalid model file path")?;
    Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..end]))))
}

#[tauri::command]
pub async fn import_local_model(
    window: WebviewWindow,
    inference: State<'_, Inference>,
) -> Result<Option<String>, String> {
    let owner = window.hwnd().map_err(|error| error.to_string())?.0 as usize;
    let core = inference.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        choose_model(owner)?
            .map(|path| import(&core, path))
            .transpose()
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn forget_local_model(inference: State<'_, Inference>, id: String) -> Result<(), String> {
    let core = inference.0.clone();
    tauri::async_runtime::spawn_blocking(move || forget(&core, &id))
        .await
        .map_err(|error| error.to_string())?
}

fn forget(core: &Core, id: &str) -> Result<(), String> {
    let _write = core
        .model_imports
        .lock()
        .map_err(|error| error.to_string())?;
    let mut models = entries(core)?;
    let before = models.len();
    models.retain(|model| model.entry.id != id);
    if before == models.len() {
        return Ok(());
    }
    save(core, models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a local GGUF file in ALIR_TEST_MODEL"]
    fn import_persists_and_forget_keeps_the_original_file() {
        let source = PathBuf::from(std::env::var_os("ALIR_TEST_MODEL").unwrap());
        let size = source.metadata().unwrap().len();
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).unwrap();
        let data_dir = std::env::temp_dir().join(format!(
            "alir-import-test-{:016x}",
            u64::from_le_bytes(random)
        ));
        let inference = Inference::open(&data_dir);
        let id = import(&inference.0, source.clone()).unwrap();
        let reopened = Inference::open(&data_dir);
        let models = entries(&reopened.0).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].path, source);
        assert_eq!(models[0].entry.id, id);
        assert_eq!(import(&reopened.0, source.clone()).unwrap(), id);
        assert_eq!(entries(&reopened.0).unwrap().len(), 1);
        forget(&reopened.0, &id).unwrap();
        assert!(entries(&reopened.0).unwrap().is_empty());
        assert_eq!(source.metadata().unwrap().len(), size);
        std::fs::remove_file(path(&reopened.0)).unwrap();
        std::fs::remove_dir(data_dir).unwrap();
    }
}
