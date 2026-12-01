use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_MAX_BLOB_BYTES: usize = 64 * 1024 * 1024; // 64 MiB safety cap

#[derive(Debug, Error)]
pub enum BlobError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("blob size {size} exceeds limit {limit}")]
    TooLarge { size: usize, limit: usize },
    #[error("invalid blob hash: {0}")]
    InvalidHash(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlobMeta {
    pub hash: String,
    pub filename: Option<String>,
    pub mime: Option<String>,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
    max_bytes: usize,
}

impl BlobStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, BlobError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        Ok(Self {
            root,
            max_bytes: DEFAULT_MAX_BLOB_BYTES,
        })
    }

    pub fn put_bytes(
        &self,
        bytes: &[u8],
        filename: Option<String>,
        mime: Option<String>,
    ) -> Result<BlobMeta, BlobError> {
        if bytes.len() > self.max_bytes {
            return Err(BlobError::TooLarge {
                size: bytes.len(),
                limit: self.max_bytes,
            });
        }
        let hash = blake3::hash(bytes).to_hex().to_string();
        let path = self.blob_path(&hash)?;
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, bytes)?;
        }
        let resolved_mime = mime.or_else(|| guess_mime(filename.as_deref(), bytes));
        Ok(BlobMeta {
            hash,
            filename,
            mime: resolved_mime,
            size: bytes.len() as u64,
        })
    }

    pub fn put_file(&self, path: impl AsRef<Path>) -> Result<BlobMeta, BlobError> {
        let path = path.as_ref();
        let bytes = fs::read(path)?;
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string());
        self.put_bytes(&bytes, filename, None)
    }

    pub fn get_bytes(&self, hash: &str) -> Result<Vec<u8>, BlobError> {
        let path = self.blob_path(hash)?;
        Ok(fs::read(path)?)
    }

    pub fn blob_path(&self, hash: &str) -> Result<PathBuf, BlobError> {
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(BlobError::InvalidHash(hash.to_string()));
        }
        let prefix = &hash[0..2];
        Ok(self.root.join(prefix).join(hash))
    }
}

fn guess_mime(filename: Option<&str>, bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some("image/png".to_string());
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg".to_string());
    }
    if bytes.starts_with(b"GIF8") {
        return Some("image/gif".to_string());
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp".to_string());
    }
    let ext = filename?.rsplit('.').next()?.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain; charset=utf-8",
        "json" => "application/json",
        _ => "application/octet-stream",
    };
    Some(mime.to_string())
}
