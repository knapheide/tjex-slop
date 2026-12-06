use std::io::Write;
use std::path::PathBuf;

use tempfile::NamedTempFile;

/// Temporary files that are deleted when this is dropped.
#[derive(Default)]
pub struct TmpFiles {
    files: Vec<NamedTempFile>,
}

impl TmpFiles {
    /// Create a temporary file with the given content and return its path.
    pub fn create(&mut self, content: &[u8]) -> std::io::Result<PathBuf> {
        let mut file = NamedTempFile::new()?;
        file.write_all(content)?;
        file.flush()?;
        let path = file.path().to_path_buf();
        self.files.push(file);
        Ok(path)
    }
}
