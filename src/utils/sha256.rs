use std::io::{self, Read};

use sha2::{Digest as _, Sha256};

/// Lowercase hex SHA-256 of `bytes`.
#[cfg(test)]
pub fn hex(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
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

    use super::*;

    #[test]
    fn hex_matches_the_standard_test_vector() {
        assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
