use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u8 = 1;
pub const EXPECTED_SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HandsetMessage {
    Start {
        session_id: u64,
        sample_rate: u32,
        #[serde(default)]
        battery_pct: Option<u8>,
    },
    Stop {
        session_id: u64,
        #[serde(default)]
        boot_id: Option<u64>,
    },
    Cancel {
        session_id: u64,
    },
    Enter,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EmptyReason {
    Silence,
    TooShort,
    Blank,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    WorkerPanic,
    TranscribeFailed,
    PasteFailed,
    UnsupportedSampleRate,
    SessionMismatch,
    InvalidMessage,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeMessage {
    Hello {
        v: u8,
        bridge_id: u64,
        model: String,
        ready: bool,
    },
    Result {
        session_id: u64,
        text: String,
        latency_ms: u64,
    },
    Empty {
        session_id: u64,
        reason: EmptyReason,
    },
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<u64>,
        code: ErrorCode,
        message: String,
    },
}
