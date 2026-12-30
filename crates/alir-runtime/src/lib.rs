pub mod catalog;
pub mod chat;
#[cfg(feature = "worker")]
pub mod engine;
#[cfg(feature = "worker")]
pub mod gpu;
pub mod gpu_plan;
#[cfg(windows)]
pub mod hardware;
#[cfg(feature = "worker")]
mod layered_qwen3;
pub mod local_gguf;
pub mod protocol;
pub mod resources;
#[cfg(windows)]
pub mod transport;
