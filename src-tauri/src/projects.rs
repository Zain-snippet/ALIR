use crate::{file_content, native_files, resources};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
    sync::{Arc, Mutex},
};
use tauri::{State, WebviewWindow};

const REPARSE_POINT: u32 = 0x400;
const LIST_LIMIT: usize = 500;

#[derive(Clone, Default)]
pub struct ProjectState(Arc<Mutex<Option<Root>>>);

#[derive(Clone, Serialize)]
struct Root {
    id: String,
    path: PathBuf,
}

#[derive(Serialize)]
pub struct Entry {
    name: String,
    folder: bool,
    bytes: u64,
}

#[derive(Serialize)]
pub struct Listing {
    entries: Vec<Entry>,
    limited: bool,
}

#[derive(Serialize)]
pub struct Snapshot {
    path: String,
    bytes: u64,
    kind: &'static str,
    text: String,
    revision: Option<String>,
}

fn local_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

fn clean_segments(relative: &str, allow_empty: bool) -> Result<Vec<&str>, String> {
    if allow_empty && relative.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<_> = relative.split(['/', '\\']).collect();
    let bad = relative.len() > 2048
        || parts.iter().any(|name| {
            let stem = name
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            let device = matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) || matches!(
                stem.strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT")),
                Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
            );
            name.is_empty()
                || name.ends_with(['.', ' '])
                || device
                || name.len() > 240
                || name.chars().any(|character| {
                    character.is_control()
                        || matches!(character, ':' | '<' | '>' | '|' | '*' | '?' | '"')
                })
        });
    if bad {
        return Err("Choose a relative file path inside the project folder.".into());
    }
    Ok(parts)
}

fn resolve(
    root: &Root,
    relative: &str,
    folder: bool,
    allow_create: bool,
) -> Result<PathBuf, String> {
    let parts = clean_segments(relative, folder)?;
    let canonical = root.path.canonicalize().map_err(display)?;
    if canonical != root.path {
        return Err("The project location changed. Open the folder again.".into());
    }
    let mut path = root.path.clone();
    for (index, part) in parts.iter().enumerate() {
        path.push(part);
        let last = index + 1 == parts.len();
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if allow_create && last && error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(path);
            }
            Err(error) => return Err(display(error)),
        };
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return Err("Linked paths and junctions cannot be opened through the project.".into());
        }
        if (folder || !last) && !metadata.is_dir() || last && !folder && !metadata.is_file() {
            return Err("The selected path has the wrong file type.".into());
        }
    }
    let absolute = path.canonicalize().map_err(display)?;
    if !absolute.starts_with(&root.path) {
        return Err("The path is outside the project.".into());
    }
    Ok(path)
}

fn view(root: &Root, folder: &str) -> Result<Listing, String> {
    let path = resolve(root, folder, true, false)?;
    let mut entries = Vec::new();
    let mut limited = false;
    for entry in fs::read_dir(path).map_err(display)?.take(LIST_LIMIT + 1) {
        if entries.len() == LIST_LIMIT {
            limited = true;
            break;
        }
        let entry = entry.map_err(display)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if clean_segments(&name, false).is_err() {
            continue;
        }
        let metadata = fs::symlink_metadata(entry.path()).map_err(display)?;
        if metadata.file_attributes() & REPARSE_POINT == 0
            && (metadata.is_dir() || metadata.is_file())
        {
            entries.push(Entry {
                name,
                folder: metadata.is_dir(),
                bytes: metadata.len(),
            });
        }
    }
    entries.sort_by(|left, right| {
        right
            .folder
            .cmp(&left.folder)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok(Listing { entries, limited })
}

fn snapshot(root: &Root, relative: String) -> Result<Snapshot, String> {
    let path = resolve(root, &relative, false, false)?;
    let file = File::open(path).map_err(display)?;
    let size = file.metadata().map_err(display)?.len();
    let limit = if size <= file_content::MAX_DOCUMENT_BYTES as u64 {
        size
    } else {
        48 * 1024
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(display)?;
    if size <= file_content::MAX_EDIT_BYTES as u64
        && bytes.len() as u64 == size
        && let Some((text, _)) = file_content::decode_text(&bytes)
        && !bytes.starts_with(b"%PDF-")
    {
        return Ok(Snapshot {
            path: relative,
            bytes: size,
            kind: "Text",
            text,
            revision: Some(digest(&bytes)),
        });
    }
    let content = file_content::extract(&bytes, size);
    Ok(Snapshot {
        path: relative,
        bytes: size,
        kind: content.kind,
        text: content.text,
        revision: None,
    })
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn edit(root: &Root, relative: &str, text: &str, revision: Option<&str>) -> Result<(), String> {
    if text.len() > file_content::MAX_EDIT_BYTES {
        return Err("A project edit can contain up to 256 KiB of text.".into());
    }
    let target = resolve(root, relative, false, revision.is_none())?;
    if let Some(revision) = revision {
        let file = File::open(&target).map_err(display)?;
        let mut bytes = Vec::new();
        file.take((file_content::MAX_EDIT_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(display)?;
        if bytes.len() > file_content::MAX_EDIT_BYTES || digest(&bytes) != revision {
            return Err("The file changed on disk. Reopen it before saving edits.".into());
        }
        let (before, encoding) =
            file_content::decode_text(&bytes).ok_or("This file cannot be edited as text.")?;
        let text = if before.contains("\r\n") && !before.replace("\r\n", "").contains('\n') {
            text.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            text.to_owned()
        };
        let encoded = file_content::encode_text(&text, encoding);
        if encoded.len() > file_content::MAX_EDIT_BYTES {
            return Err("The encoded file exceeds 256 KiB.".into());
        }
        return resources::write_atomic(&target, &encoded).map_err(display);
    }
    let encoded = file_content::encode_new_file(&target, text)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(display)?;
    let written = file.write_all(&encoded).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(&target);
    }
    written.map_err(display)
}

fn selected(state: &ProjectState, id: &str) -> Result<Root, String> {
    state
        .0
        .lock()
        .map_err(display)?
        .as_ref()
        .filter(|root| root.id == id)
        .cloned()
        .ok_or_else(|| "Open the project folder again.".to_owned())
}

#[tauri::command]
pub async fn open_project(
    window: WebviewWindow,
    project: State<'_, ProjectState>,
) -> Result<Option<serde_json::Value>, String> {
    let owner = window.hwnd().map_err(display)?.0 as usize;
    let state = project.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = native_files::choose_folder(owner)? else { return Ok(None); };
        if !local_path(&path) { return Err("Choose a project folder on a local drive.".into()); }
        let path = path.canonicalize().map_err(display)?;
        if !local_path(&path) || !path.is_dir() { return Err("Choose a project folder on a local drive.".into()); }
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(display)?;
        let id = id.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        let display_path = path.to_string_lossy();
        let info = serde_json::json!({"id": id, "path": display_path.strip_prefix(r"\\?\").unwrap_or(&display_path)});
        *state.0.lock().map_err(display)? = Some(Root { id, path });
        Ok(Some(info))
    }).await.map_err(display)?
}

#[tauri::command]
pub async fn list_project_files(
    project: State<'_, ProjectState>,
    id: String,
    folder: String,
) -> Result<Listing, String> {
    let root = selected(project.inner(), &id)?;
    tauri::async_runtime::spawn_blocking(move || view(&root, &folder))
        .await
        .map_err(display)?
}

#[tauri::command]
pub async fn read_project_file(
    project: State<'_, ProjectState>,
    id: String,
    path: String,
) -> Result<Snapshot, String> {
    let root = selected(project.inner(), &id)?;
    tauri::async_runtime::spawn_blocking(move || snapshot(&root, path))
        .await
        .map_err(display)?
}

#[tauri::command]
pub async fn save_project_file(
    project: State<'_, ProjectState>,
    id: String,
    path: String,
    text: String,
    revision: Option<String>,
) -> Result<(), String> {
    let state = project.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let active = state.0.lock().map_err(display)?;
        let root = active
            .as_ref()
            .filter(|root| root.id == id)
            .ok_or("Open the project folder again.")?;
        edit(root, &path, &text, revision.as_deref())
    })
    .await
    .map_err(display)?
}

#[tauri::command]
pub async fn save_text_as(
    window: WebviewWindow,
    name: String,
    text: String,
) -> Result<Option<String>, String> {
    if text.len() > file_content::MAX_EDIT_BYTES {
        return Err("Export can contain up to 256 KiB of text.".into());
    }
    let owner = window.hwnd().map_err(display)?.0 as usize;
    let name = if clean_segments(&name, false).is_ok_and(|parts| parts.len() == 1) {
        name
    } else {
        "alir-output.txt".into()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = native_files::save_as(owner, &name)? else {
            return Ok(None);
        };
        if !local_path(&path) {
            return Err("Choose a save location on a local drive.".into());
        }
        let encoded = file_content::encode_new_file(&path, &text)?;
        resources::write_atomic(&path, &encoded).map_err(display)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(display)?
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_writes_check_boundaries_and_revisions() {
        let path = std::env::temp_dir().join(format!("alir-project-test-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let root = Root {
            id: "test".into(),
            path: path.canonicalize().unwrap(),
        };
        assert!(edit(&root, "../outside.txt", "outside", None).is_err());
        assert!(edit(&root, "report.txt:alternate", "stream", None).is_err());
        edit(&root, "report.txt", "original", None).unwrap();
        assert!(edit(&root, "report.txt", "invalid overwrite", None).is_err());
        let original = snapshot(&root, "report.txt".into()).unwrap();
        fs::write(path.join("report.txt"), "changed externally").unwrap();
        assert!(edit(&root, "report.txt", "stale", original.revision.as_deref()).is_err());
        let current = snapshot(&root, "report.txt".into()).unwrap();
        edit(
            &root,
            "report.txt",
            "reviewed edit",
            current.revision.as_deref(),
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(path.join("report.txt")).unwrap(),
            "reviewed edit"
        );
        fs::remove_file(path.join("report.txt")).unwrap();
        fs::remove_dir(path).unwrap();
    }
}
