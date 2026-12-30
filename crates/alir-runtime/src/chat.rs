use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

#[cfg(feature = "worker")]
impl Role {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Generate {
    pub messages: Vec<Message>,
    pub max_tokens: usize,
    pub greedy: bool,
    #[serde(default)]
    pub compact: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    EndOfTurn,
    Limit,
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationStats {
    pub finish: Finish,
    pub prompt_tokens: usize,
    pub omitted_turns: usize,
    pub generated_tokens: usize,
    pub time_to_first_token_ms: Option<u64>,
    pub elapsed_ms: u64,
    pub tokens_per_second: f64,
    pub peak_worker_commit_mib: Option<u64>,
}
