//! ShotFairy infrastructure: session store, assets, export files, settings.
//! Ported from ShotFairy.Infrastructure and the data helpers of ShotFairy.App.

mod error;
pub mod export;
pub mod history;
pub mod paths;
pub mod session_store;
pub mod settings;

pub use error::{InfraError, InfraResult};

use std::path::{Path, PathBuf};

pub(crate) const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Fails when the file does not start with the PNG signature.
pub(crate) fn has_png_signature(path: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut signature = [0u8; 8];
    let mut file = std::fs::File::open(path)?;
    let mut read = 0;
    while read < signature.len() {
        let n = file.read(&mut signature[read..])?;
        if n == 0 {
            break;
        }
        read += n;
    }
    Ok(read == signature.len() && signature == PNG_SIGNATURE)
}

/// Lower-case hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut hasher = Sha256::new();
    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0u8; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Removes a temporary file if it is still there.
pub(crate) struct TempFileGuard(pub PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}
