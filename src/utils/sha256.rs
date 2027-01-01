use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest as _, Sha256};

/// Lowercase hex SHA-256 of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

/// Lowercase hex SHA-256 of the file at `path`, read in 64 KiB blocks.
pub fn hex_file(path: &Path) -> io::Result<String> {
    hex_reader(&mut File::open(path)?)
}

/// Lowercase hex SHA-256 from the reader's current position to EOF.
pub fn hex_reader(reader: &mut impl Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let size = reader.read(&mut buffer)?;
        if size == 0 {
            return Ok(to_hex(&hash.finalize()));
        }
        hash.update(&buffer[..size]);
    }
}

/// Lowercase hex of an existing digest.
pub fn to_hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use super::*;

    #[test]
    fn hex_matches_the_standard_test_vector() {
        assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn hex_file_hashes_whole_files_and_reports_missing_ones() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("blob");
        // Several buffers long, so the loop runs more than once.
        let bytes: Vec<u8> = (0..200_000).map(|index| (index % 251) as u8).collect();
        std::fs::write(&path, &bytes)?;
        assert_eq!(hex_file(&path)?, hex(&bytes));
        assert!(matches!(
            hex_file(&directory.path().join("missing")),
            Err(error) if error.kind() == io::ErrorKind::NotFound
        ));
        Ok(())
    }
}
