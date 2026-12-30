use crate::chat::{Generate, GenerationStats};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::path::PathBuf;

pub const VERSION: u16 = 4;
pub const MAX_FRAME: usize = 64 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub id: u64,
    pub command: Command,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Probe,
    Load(Load),
    Generate(Generate),
    Cancel,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Load {
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_model: Option<crate::catalog::ModelEntry>,
    pub path: PathBuf,
    pub context: usize,
    pub threads: u32,
    pub device: Placement,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Placement {
    Cpu,
    Cuda {
        adapter_id: String,
        memory_bytes: u64,
    },
    CudaSplit {
        adapters: Vec<GpuBudget>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GpuBudget {
    pub adapter_id: String,
    pub memory_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GpuStage {
    pub adapter_id: String,
    pub first_layer: usize,
    pub layer_count: usize,
    pub estimated_mib: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Loaded {
    pub load_ms: u64,
    pub stages: Vec<GpuStage>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub version: u16,
    pub id: u64,
    pub result: Reply,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ready,
    Loaded(Loaded),
    Text(String),
    Done(GenerationStats),
    Error(String),
    Stopped(String),
}

pub fn serve(stream: &mut (impl Read + Write)) -> io::Result<()> {
    let request: Request = read_message(stream)?;
    validate_identity(request.version, request.id, 1)?;
    if !matches!(request.command, Command::Probe) {
        return Err(invalid("worker handshake requires Probe"));
    }
    write_message(
        stream,
        &Response {
            version: VERSION,
            id: request.id,
            result: Reply::Ready,
        },
    )
}

pub fn probe(stream: &mut (impl Read + Write)) -> io::Result<()> {
    write_message(
        stream,
        &Request {
            version: VERSION,
            id: 1,
            command: Command::Probe,
        },
    )?;
    let response: Response = read_message(stream)?;
    validate_identity(response.version, response.id, 1)?;
    match response.result {
        Reply::Ready => Ok(()),
        _ => Err(invalid("unexpected worker handshake reply")),
    }
}

pub(crate) fn validate_identity(version: u16, id: u64, expected_id: u64) -> io::Result<()> {
    if version != VERSION || id == 0 || id != expected_id {
        return Err(invalid("IPC version or request ID mismatch"));
    }
    Ok(())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn read_message<T: DeserializeOwned>(stream: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(invalid("IPC frame size outside allowed range"));
    }
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    serde_json::from_slice(&payload).map_err(io::Error::other)
}

pub fn write_message<T: Serialize>(stream: &mut impl Write, message: &T) -> io::Result<()> {
    let payload = serde_json::to_vec(message).map_err(io::Error::other)?;
    if payload.is_empty() || payload.len() > MAX_FRAME {
        return Err(invalid("IPC frame size outside allowed range"));
    }
    stream.write_all(&(payload.len() as u32).to_le_bytes())?;
    stream.write_all(&payload)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rejects_invalid_frame_before_reading_payload() {
        for size in [0, MAX_FRAME as u32 + 1, u32::MAX] {
            let error = read_message::<Request>(&mut &size.to_le_bytes()[..]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn rejects_truncated_payload() {
        let error = read_message::<Request>(&mut &[4, 0, 0, 0, b'{'][..]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn rejects_unknown_fields_and_commands() {
        for json in [
            r#"{"version":1,"id":1,"command":"probe","extra":true}"#,
            r#"{"version":1,"id":1,"command":"other"}"#,
        ] {
            let mut bytes = (json.len() as u32).to_le_bytes().to_vec();
            bytes.extend_from_slice(json.as_bytes());
            assert!(read_message::<Request>(&mut &bytes[..]).is_err());
        }
    }

    #[test]
    fn validates_version_and_id_before_reply() {
        for (version, id) in [(0, 1), (VERSION, 0), (VERSION, 2)] {
            let mut bytes = Vec::new();
            write_message(
                &mut bytes,
                &Request {
                    version,
                    id,
                    command: Command::Probe,
                },
            )
            .unwrap();
            assert!(serve(&mut Cursor::new(bytes)).is_err());
        }
    }

    #[test]
    fn replies_with_matching_version_and_id() {
        let mut bytes = Vec::new();
        write_message(
            &mut bytes,
            &Request {
                version: VERSION,
                id: 1,
                command: Command::Probe,
            },
        )
        .unwrap();
        let request_len = bytes.len();
        let mut exchange = Cursor::new(bytes);
        serve(&mut exchange).unwrap();
        let reply: Response = read_message(&mut &exchange.into_inner()[request_len..]).unwrap();
        assert_eq!((reply.version, reply.id), (VERSION, 1));
        assert!(matches!(reply.result, Reply::Ready));
    }
}
