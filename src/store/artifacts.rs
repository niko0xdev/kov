use crate::error::{KovError, KovResult};
use crate::types::Digest;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Content-addressed artifact store under `.kov/artifacts/sha256/<hex>` (§19.1).
#[derive(Debug, Clone)]
pub struct ArtifactStore {
    root: PathBuf,
}

impl ArtifactStore {
    pub fn new(kov_dir: &Path) -> Self {
        Self {
            root: kov_dir.join("artifacts").join("sha256"),
        }
    }

    pub fn ensure_dir(&self) -> KovResult<()> {
        fs::create_dir_all(&self.root)?;
        Ok(())
    }

    /// Writes bytes atomically under their SHA-256 digest without overwriting existing different content.
    pub fn put_bytes(&self, data: &[u8]) -> KovResult<Digest> {
        self.ensure_dir()?;
        let digest = Digest::from_sha256_bytes(data);
        let dest = self.path_for(&digest)?;
        if dest.exists() {
            let existing = self.read_verified_bytes(&digest)?;
            if existing != data {
                return Err(KovError::system(
                    "ARTIFACT_COLLISION",
                    format!("content digest collision for {digest}"),
                ));
            }
            return Ok(digest);
        }
        atomic_write_bytes(&dest, data)?;
        Ok(digest)
    }

    pub fn path_for(&self, digest: &Digest) -> KovResult<PathBuf> {
        let hex = digest.hex_part();
        if hex.len() != 64 || hex.contains('/') || hex.contains('\\') || hex.contains("..") {
            return Err(KovError::contract_invalid(
                "INVALID_DIGEST",
                "unsafe artifact digest",
            ));
        }
        Ok(self.root.join(hex))
    }

    pub fn read_verified_bytes(&self, digest: &Digest) -> KovResult<Vec<u8>> {
        let path = self.path_for(digest)?;
        let meta = fs::symlink_metadata(&path).map_err(|_| {
            KovError::contract_invalid("ARTIFACT_NOT_FOUND", format!("missing artifact {digest}"))
        })?;
        if meta.file_type().is_symlink() {
            return Err(KovError::policy_denied(
                "ARTIFACT_SYMLINK_FORBIDDEN",
                format!("artifact path {digest} must not be a symlink"),
            ));
        }
        let bytes = fs::read(&path)?;
        let actual = Digest::from_sha256_bytes(&bytes);
        if &actual != digest {
            return Err(KovError::contract_invalid(
                "ARTIFACT_INTEGRITY_FAILED",
                format!("artifact {digest} corrupted (actual {actual})"),
            ));
        }
        Ok(bytes)
    }

    pub fn read_verified_utf8(&self, digest: &Digest) -> KovResult<String> {
        let bytes = self.read_verified_bytes(digest)?;
        String::from_utf8(bytes)
            .map_err(|e| KovError::contract_invalid("ARTIFACT_INVALID_UTF8", e.to_string()))
    }
}

/// Atomically writes bytes via sibling temporary file + rename.
pub fn atomic_write_bytes(dest: &Path, data: &[u8]) -> KovResult<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".tmp-{}-{}",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("kov"),
        Uuid::new_v4()
    );
    let tmp_path = dest.with_file_name(tmp_name);
    {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, dest)?;
    Ok(())
}
