use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// Process exit codes defined by the Kov CLI ABI (§8.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[repr(i32)]
pub enum ExitCode {
    Ok = 0,
    GateFailed = 1,
    CircuitBreaker = 2,
    ContractInvalid = 3,
    PolicyDenied = 4,
    InvalidTransition = 5,
    RevisionConflict = 6,
    CapabilityUnavailable = 7,
    SystemError = 10,
}

impl ExitCode {
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Unified domain and infrastructure error type.
#[derive(Debug, Error)]
pub enum KovError {
    #[error("{reason_code}: {message}")]
    Domain {
        exit_code: ExitCode,
        reason_code: String,
        message: String,
        retryable: bool,
    },
}

impl KovError {
    pub fn new(
        exit_code: ExitCode,
        reason_code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self::Domain {
            exit_code,
            reason_code: reason_code.into(),
            message: redact_secrets(&message.into()),
            retryable,
        }
    }

    pub fn contract_invalid(reason_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ExitCode::ContractInvalid, reason_code, message, false)
    }

    pub fn policy_denied(reason_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ExitCode::PolicyDenied, reason_code, message, false)
    }

    pub fn invalid_transition(reason_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ExitCode::InvalidTransition, reason_code, message, false)
    }

    pub fn revision_conflict(reason_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ExitCode::RevisionConflict, reason_code, message, true)
    }

    pub fn gate_failed(reason_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ExitCode::GateFailed, reason_code, message, false)
    }

    pub fn circuit_breaker(reason_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ExitCode::CircuitBreaker, reason_code, message, false)
    }

    pub fn capability_unavailable(
        reason_code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(ExitCode::CapabilityUnavailable, reason_code, message, false)
    }

    pub fn system(reason_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(ExitCode::SystemError, reason_code, message, true)
    }

    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::Domain { exit_code, .. } => *exit_code,
        }
    }

    pub fn reason_code(&self) -> &str {
        match self {
            Self::Domain { reason_code, .. } => reason_code,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Domain { message, .. } => message,
        }
    }

    pub fn retryable(&self) -> bool {
        match self {
            Self::Domain { retryable, .. } => *retryable,
        }
    }
}

impl From<std::io::Error> for KovError {
    fn from(err: std::io::Error) -> Self {
        Self::system("IO_ERROR", err.to_string())
    }
}

impl From<serde_json::Error> for KovError {
    fn from(err: serde_json::Error) -> Self {
        Self::contract_invalid("JSON_ERROR", err.to_string())
    }
}

impl From<rusqlite::Error> for KovError {
    fn from(err: rusqlite::Error) -> Self {
        Self::system("SQLITE_ERROR", err.to_string())
    }
}

/// Redacts common credential/token/secret patterns from diagnostic text (NFR-06).
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_string();
    let prefixes = [
        "ghp_",
        "gho_",
        "github_pat_",
        "sk-",
        "AIza",
        "AKIA",
        "Bearer ",
        "bearer ",
        "TOKEN=",
        "SECRET=",
        "PASSWORD=",
        "API_KEY=",
    ];
    for prefix in prefixes {
        while let Some(idx) = out.find(prefix) {
            let start = idx + prefix.len();
            let rest = &out[start..];
            let end_offset = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | ')'))
                .unwrap_or(rest.len());
            if end_offset == 0 {
                break;
            }
            let replacement = "[REDACTED]";
            if &out[start..start + end_offset] == replacement {
                break;
            }
            out.replace_range(start..start + end_offset, replacement);
        }
    }
    out
}

pub type KovResult<T> = Result<T, KovError>;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StructuredError {
    pub protocol_version: String,
    pub status: String,
    pub reason_code: String,
    pub message: String,
    pub retryable: bool,
    pub exit_code: i32,
}

impl fmt::Display for StructuredError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.exit_code, self.reason_code, self.message)
    }
}
