use crate::{inference::Inference, resources::write_atomic};
use alir_runtime::chat::{Message, Role};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
};
use tauri::State;

const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_HEADER: u64 = 2048;
const MAX_CHATS: usize = 100;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Header {
    version: u8,
    id: String,
    title: String,
    updated_at: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatFile {
    id: String,
    title: String,
    updated_at: u64,
    context_start: usize,
    messages: Vec<Message>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Transcript {
    context_start: usize,
    messages: Vec<Message>,
}

fn path_for(directory: &Path, id: &str) -> io::Result<PathBuf> {
    let valid = id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
            }
        });
    if !valid {
        return Err(io::Error::other("Invalid chat identifier"));
    }
    Ok(directory.join(format!("{id}.jsonl")))
}

fn read_header(reader: &mut BufReader<File>) -> io::Result<Header> {
    let mut line = Vec::new();
    (&mut *reader)
        .take(MAX_HEADER)
        .read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\n") {
        return Err(io::Error::other("Chat header exceeds its size limit"));
    }
    let header: Header = serde_json::from_slice(&line).map_err(io::Error::other)?;
    if header.version != 1 {
        return Err(io::Error::other("Unsupported chat file version"));
    }
    Ok(header)
}

fn validate(chat: &ChatFile) -> io::Result<()> {
    if chat.title.trim().is_empty()
        || chat.title.chars().count() > 80
        || chat.messages.len() > 1000
        || !chat.messages.len().is_multiple_of(2)
        || chat.context_start > chat.messages.len()
        || !chat.context_start.is_multiple_of(2)
    {
        return Err(io::Error::other("Invalid chat metadata"));
    }
    for (index, message) in chat.messages.iter().enumerate() {
        let expected = if index % 2 == 0 {
            Role::User
        } else {
            Role::Assistant
        };
        if message.role != expected || message.content.len() > 65_536 {
            return Err(io::Error::other("Invalid chat message"));
        }
    }
    Ok(())
}

fn open_chat(directory: &Path, id: &str) -> io::Result<ChatFile> {
    let file = File::open(path_for(directory, id)?)?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(io::Error::other("Chat file exceeds 4 MiB"));
    }
    let mut reader = BufReader::new(file);
    let header = read_header(&mut reader)?;
    if header.id != id {
        return Err(io::Error::other("Chat file identity mismatch"));
    }
    let transcript: Transcript =
        serde_json::from_reader(reader.take(MAX_FILE)).map_err(io::Error::other)?;
    let chat = ChatFile {
        id: header.id,
        title: header.title,
        updated_at: header.updated_at,
        context_start: transcript.context_start,
        messages: transcript.messages,
    };
    validate(&chat)?;
    Ok(chat)
}

fn list_chats(directory: &Path) -> io::Result<Vec<Header>> {
    let files = match fs::read_dir(directory) {
        Ok(files) => files,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut chats = Vec::new();
    for entry in files {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|part| part.to_str()) != Some("jsonl")
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        let header = read_header(&mut BufReader::new(File::open(&path)?))?;
        if path_for(directory, &header.id)? != path {
            return Err(io::Error::other("Chat file identity mismatch"));
        }
        chats.push(header);
        if chats.len() > MAX_CHATS {
            return Err(io::Error::other("Chat library exceeds 100 files"));
        }
    }
    chats.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(chats)
}

fn save_chat(directory: &Path, chat: ChatFile) -> io::Result<()> {
    validate(&chat)?;
    let path = path_for(directory, &chat.id)?;
    if !path.exists() && list_chats(directory)?.len() >= MAX_CHATS {
        return Err(io::Error::other("Local chat limit reached"));
    }
    fs::create_dir_all(directory)?;
    let mut bytes = serde_json::to_vec(&Header {
        version: 1,
        id: chat.id,
        title: chat.title,
        updated_at: chat.updated_at,
    })
    .map_err(io::Error::other)?;
    bytes.push(b'\n');
    serde_json::to_writer(
        &mut bytes,
        &Transcript {
            context_start: chat.context_start,
            messages: chat.messages,
        },
    )
    .map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io::Error::other(
            "Chat file exceeds 4 MiB. Start a new chat.",
        ));
    }
    write_atomic(&path, &bytes)
}

fn directory(state: &Inference) -> PathBuf {
    state.0.data_dir.join("chats")
}

#[tauri::command]
pub async fn list_local_chats(state: State<'_, Inference>) -> Result<Vec<Header>, String> {
    let directory = directory(&state);
    blocking(move || list_chats(&directory)).await
}

#[tauri::command]
pub async fn open_local_chat(state: State<'_, Inference>, id: String) -> Result<ChatFile, String> {
    let directory = directory(&state);
    blocking(move || open_chat(&directory, &id)).await
}

#[tauri::command]
pub async fn save_local_chat(state: State<'_, Inference>, chat: ChatFile) -> Result<(), String> {
    let directory = directory(&state);
    blocking(move || save_chat(&directory, chat)).await
}

#[tauri::command]
pub async fn delete_local_chat(state: State<'_, Inference>, id: String) -> Result<(), String> {
    let directory = directory(&state);
    blocking(move || fs::remove_file(path_for(&directory, &id)?)).await
}

async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_reopens_independent_files() {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let directory =
            std::env::temp_dir().join(format!("alir-chat-test-{:x}", u64::from_le_bytes(random)));
        let ids = [
            "aaaaaaaa-0000-4000-8000-000000000001",
            "aaaaaaaa-0000-4000-8000-000000000002",
        ];
        for (index, id) in ids.iter().enumerate() {
            save_chat(
                &directory,
                ChatFile {
                    id: id.to_string(),
                    title: format!("Chat {index}"),
                    updated_at: index as u64,
                    context_start: 0,
                    messages: vec![
                        Message {
                            role: Role::User,
                            content: format!("Question {index}"),
                        },
                        Message {
                            role: Role::Assistant,
                            content: format!("Reply {index}"),
                        },
                    ],
                },
            )
            .unwrap();
        }
        assert_eq!(list_chats(&directory).unwrap()[0].id, ids[1]);
        assert_eq!(
            open_chat(&directory, ids[0]).unwrap().messages[0].content,
            "Question 0"
        );
        fs::remove_file(path_for(&directory, ids[1]).unwrap()).unwrap();
        assert_eq!(list_chats(&directory).unwrap().len(), 1);
        assert!(path_for(&directory, "../resources.json").is_err());
        fs::remove_file(path_for(&directory, ids[0]).unwrap()).unwrap();
        fs::remove_dir(directory).unwrap();
    }
}
