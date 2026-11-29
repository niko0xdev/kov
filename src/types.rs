use crate::error::{KovError, KovResult};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

macro_rules! validated_string {
    ($name:ident, $doc:expr, $validator:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, JsonSchema)]
        #[schemars(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> KovResult<Self> {
                let s = value.into();
                $validator(&s)?;
                Ok(Self(s))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let s = String::deserialize(deserializer)?;
                Self::new(s).map_err(serde::de::Error::custom)
            }
        }
    };
}

fn validate_nonempty_id(field: &str, s: &str) -> KovResult<()> {
    if s.is_empty() || s.len() > 128 {
        return Err(KovError::contract_invalid(
            "INVALID_IDENTIFIER",
            format!("{field} must be 1..=128 characters"),
        ));
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(KovError::contract_invalid(
            "INVALID_IDENTIFIER",
            format!("{field} contains invalid characters: {s}"),
        ));
    }
    if s.contains("..") {
        return Err(KovError::contract_invalid(
            "INVALID_IDENTIFIER",
            format!("{field} must not contain '..'"),
        ));
    }
    Ok(())
}

validated_string!(TaskId, "Validated Kov task identifier.", |s: &str| {
    validate_nonempty_id("task_id", s)
});

validated_string!(
    ObligationId,
    "Stable requirement, acceptance, invariant, or constraint ID.",
    |s: &str| validate_nonempty_id("obligation_id", s)
);

validated_string!(
    CheckId,
    "Unique hard or soft gate check identifier.",
    |s: &str| validate_nonempty_id("check_id", s)
);

validated_string!(ActorId, "Authenticated or host actor identifier.", |s: &str| {
    if s.trim().is_empty() || s.len() > 256 || s.contains('<') || s.contains('>') {
        return Err(KovError::contract_invalid(
            "INVALID_ACTOR_ID",
            "actor_id must be non-empty, <= 256 chars, and not a placeholder",
        ));
    }
    Ok(())
});

validated_string!(RepoId, "Canonical repository identifier (e.g., org/repo).", |s: &str| {
    if s.trim().is_empty()
        || s.len() > 256
        || s.contains('\0')
        || s.contains('<')
        || s.contains('>')
        || s.contains("..")
    {
        return Err(KovError::contract_invalid(
            "INVALID_REPO_ID",
            format!("invalid repository id: {s}"),
        ));
    }
    Ok(())
});

validated_string!(Digest, "SHA-256 content digest (`sha256:<64 hex>`).", |s: &str| {
    let Some(hex_part) = s.strip_prefix("sha256:") else {
        return Err(KovError::contract_invalid(
            "INVALID_DIGEST",
            format!("digest must start with 'sha256:': {s}"),
        ));
    };
    if hex_part.len() != 64 || !hex_part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(KovError::contract_invalid(
            "INVALID_DIGEST",
            format!("digest must be sha256 followed by 64 lowercase hex chars: {s}"),
        ));
    }
    Ok(())
});

impl Digest {
    pub fn from_sha256_bytes(bytes: &[u8]) -> Self {
        use sha2::{Digest as _, Sha256};
        let hash = Sha256::digest(bytes);
        Self(format!("sha256:{}", hex::encode(hash)))
    }

    pub fn hex_part(&self) -> &str {
        self.0.strip_prefix("sha256:").unwrap_or(&self.0)
    }
}

validated_string!(
    GitOid,
    "Full immutable Git object ID (40 SHA-1 or 64 SHA-256 hex chars).",
    |s: &str| {
        if (s.len() != 40 && s.len() != 64)
            || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(KovError::contract_invalid(
                "INVALID_GIT_OID",
                format!("git object id must be full 40 or 64 lowercase hex chars: {s}"),
            ));
        }
        Ok(())
    }
);

validated_string!(
    RepoRelativePath,
    "Normalized repository-relative path without traversal, NUL, or absolute prefix.",
    |s: &str| validate_repo_relative_path(s)
);

pub fn validate_repo_relative_path(s: &str) -> KovResult<()> {
    if s.is_empty() {
        return Err(KovError::contract_invalid(
            "INVALID_PATH",
            "path must not be empty",
        ));
    }
    if s.contains('\0') || s.chars().any(|c| c.is_control()) {
        return Err(KovError::contract_invalid(
            "INVALID_PATH",
            "path contains NUL or control characters",
        ));
    }
    if s.contains('\\') {
        return Err(KovError::contract_invalid(
            "INVALID_PATH",
            format!("path must use forward slashes: {s}"),
        ));
    }
    if s.starts_with('/') {
        return Err(KovError::contract_invalid(
            "INVALID_PATH",
            format!("absolute path is forbidden: {s}"),
        ));
    }
    // Windows drive prefix check
    if s.len() >= 2 && s.as_bytes()[1] == b':' && s.as_bytes()[0].is_ascii_alphabetic() {
        return Err(KovError::contract_invalid(
            "INVALID_PATH",
            format!("drive-qualified path is forbidden: {s}"),
        ));
    }
    if s != "." {
        for seg in s.split('/') {
            if seg.is_empty() || seg == "." || seg == ".." {
                return Err(KovError::contract_invalid(
                    "INVALID_PATH",
                    format!("path contains unsafe segment '{seg}': {s}"),
                ));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryAction {
    LocalOnly,
    CreateReadyPr,
    AutoMerge,
}

impl DeliveryAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LocalOnly => "local_only",
            Self::CreateReadyPr => "create_ready_pr",
            Self::AutoMerge => "auto_merge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum TrustLevel {
    LocalObserved,
    TrustedAttested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ObligationStatus {
    Pending,
    Pass,
    Fail,
    Stale,
    Blocked,
    Inconclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CheckResult {
    Pass,
    Fail,
    Inconclusive,
    Blocked,
    NotRun,
}
