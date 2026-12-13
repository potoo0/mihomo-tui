use std::io::{self, Read, Seek, SeekFrom};
use std::str::from_utf8;

use memchr::memmem;

/// Magic of the build information the Go linker writes into every binary. Decoding follows
/// `unstrip` (MIT OR Apache-2.0), `src/buildinfo/mod.rs`.
const MAGIC: &[u8] = b"\xff Go buildinf:";
/// Longest record read back for decoding. Mihomo's takes about 10 KiB.
const MAX_RECORD: usize = 64 * 1024;

/// Scans the executable from the beginning for Go build information.
pub fn read(reader: &mut (impl Read + Seek)) -> io::Result<Option<String>> {
    reader.rewind()?;
    let mut scanner = Scanner::default();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let size = reader.read(&mut buffer)?;
        if size == 0 {
            return scanner.finish(reader);
        }
        scanner.push(&buffer[..size]);
    }
}

/// Finds the build information of a Go executable while its bytes are read.
#[derive(Default)]
struct Scanner {
    /// Offsets of the headers found so far.
    headers: Vec<u64>,
    /// A header may straddle two chunks, so the window keeps the bytes with which the next
    /// chunk could complete one.
    window: Vec<u8>,
    /// Offset of the window's first byte in the executable.
    start: u64,
}

impl Scanner {
    /// Feeds the next chunk of the executable.
    fn push(&mut self, chunk: &[u8]) {
        let Self { headers, window, start } = self;
        window.extend_from_slice(chunk);
        let mut rest = window.as_slice();
        let mut offset = *start;
        while let Some(index) = memmem::find(rest, MAGIC) {
            rest = &rest[index..];
            offset += index as u64;
            if rest.len() == MAGIC.len() {
                break; // The next chunk supplies the pointer size.
            }
            // The pointer size after the magic is 4 or 8, which rules out most chance matches.
            if matches!(rest[MAGIC.len()], 4 | 8) {
                headers.push(offset);
            }
            rest = &rest[1..];
            offset += 1;
        }
        let cut = window.len().saturating_sub(MAGIC.len());
        *start += cut as u64;
        window.copy_within(cut.., 0);
        window.truncate(MAGIC.len());
    }

    /// Reads back the headers found so far and returns the first one that decodes.
    ///
    /// # Errors
    ///
    /// Returns the errors of reading `reader`.
    fn finish(self, reader: &mut (impl Read + Seek)) -> io::Result<Option<String>> {
        for offset in self.headers {
            // Decoding needs the whole record, so it is read again now that its offset is known.
            reader.seek(SeekFrom::Start(offset))?;
            let mut record = Vec::new();
            (&mut *reader).take(MAX_RECORD as u64).read_to_end(&mut record)?;
            if let Some(info) = inline_build_info(&record) {
                return Ok(Some(info));
            }
        }
        Ok(None)
    }
}

/// Reads the version and module strings of the inline record that starts at `bytes`.
fn inline_build_info(bytes: &[u8]) -> Option<String> {
    // Bit 1 of the flags byte selects inline strings; older binaries store pointers instead.
    match bytes.get(15)? {
        flags if flags & 2 != 0 => {}
        _ => return None,
    }
    let (version, rest) = varint_bytes(bytes.get(32..)?)?;
    // The module information is by far the larger part. When it does not fit in what was
    // read back, the version alone is still worth showing.
    let (module, _) = varint_bytes(rest).unwrap_or_default();
    let version = from_utf8(version).ok()?;
    Some(match module_path(module) {
        Some(path) => format!("Go build: {version:?}, module {path:?}"),
        None => format!("Go build: {version:?}"),
    })
}

/// Reads the ULEB128 length that the Go linker writes, and the bytes it counts.
fn varint_bytes(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut length = 0u64;
    // Ten bytes encode the largest length; a longer prefix is malformed.
    for (index, &byte) in bytes.iter().enumerate().take(10) {
        length |= u64::from(byte & 0x7f) << (index * 7);
        if byte & 0x80 == 0 {
            let length = usize::try_from(length).ok()?;
            return bytes[index + 1..].split_at_checked(length);
        }
    }
    None
}

/// Returns the main module path of a modinfo blob, as `runtime.trimModinfo` reads it.
fn module_path(module: &[u8]) -> Option<&str> {
    // The linker frames the blob with 16-byte sentinels.
    let inner = if module.len() >= 33 && module[module.len() - 17] == b'\n' {
        &module[16..module.len() - 16]
    } else {
        module
    };
    from_utf8(inner).ok()?.lines().find_map(|line| line.strip_prefix("path\t"))
}

#[cfg(test)]
mod tests {
    use std::env::var_os;
    use std::fs::File;
    use std::io::Cursor;
    use std::path::PathBuf;

    use super::*;

    /// Writes the ULEB128 length that the Go linker writes.
    fn varint(mut length: usize) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (length & 0x7f) as u8;
            length >>= 7;
            out.push(if length == 0 { byte } else { byte | 0x80 });
            if length == 0 {
                return out;
            }
        }
    }

    /// Builds the inline record of a binary with `version` and the given modinfo blob.
    fn record(version: &str, module: &[u8]) -> Vec<u8> {
        let mut record = MAGIC.to_vec();
        record.extend_from_slice(&[8, 2]);
        record.extend_from_slice(&[0; 16]);
        record.extend(varint(version.len()));
        record.extend_from_slice(version.as_bytes());
        record.extend(varint(module.len()));
        record.extend_from_slice(module);
        record
    }

    /// Builds a modinfo blob of at least `padding` bytes, framed as the linker frames it.
    fn module(path: &str, padding: usize) -> Vec<u8> {
        let mut text = format!("path\t{path}\nmod\texample.org/main v1.0.0\n").into_bytes();
        while text.len() < padding {
            text.extend_from_slice(b"dep\texample.org/dependency v1.2.3\n");
        }
        text.push(b'\n');
        let mut module = vec![0x16; 16];
        module.extend(text);
        module.extend_from_slice(&[0x92; 16]);
        module
    }

    fn build_info_of(file: Vec<u8>) -> Option<String> {
        read(&mut Cursor::new(file)).unwrap()
    }

    #[test]
    fn reads_inline_records_at_any_offset_and_of_any_size() {
        const EXPECTED: &str = "Go build: \"go1.24.5\", module \"example.org/main\"";
        // Around the 64 KiB chunk grid: inside a chunk, ending on its boundary, straddling it
        // and starting right after it. The larger blob needs a three-byte length and reaches
        // over a boundary by more than the bytes kept between two chunks.
        for padding in [8000, 20000] {
            let record = record("go1.24.5", &module("example.org/main", padding));
            for offset in [0, 1000, 65536 - 14, 65536 - 7, 65536 - 1, 65536, 65536 * 3 - 7900] {
                let mut file = vec![0; offset];
                file.extend_from_slice(&record);
                file.extend_from_slice(&[0; 200_000]);
                assert_eq!(
                    build_info_of(file).as_deref(),
                    Some(EXPECTED),
                    "{padding} bytes at {offset}"
                );
            }
        }
    }

    #[test]
    fn skips_unreadable_headers_and_reports_a_version_without_a_module() {
        let mut file = vec![0; 1000];
        // Neither header can be read: the pointer size is wrong, then the strings are pointers.
        file.extend_from_slice(b"\xff Go buildinf:\x41");
        file.extend_from_slice(&[0; 100 * 1024]);
        file.extend_from_slice(b"\xff Go buildinf:\x08\x00");
        file.extend_from_slice(&[0; 100]);
        file.extend_from_slice(&record("go1.24.5", &[]));
        assert_eq!(build_info_of(file).as_deref(), Some("Go build: \"go1.24.5\""));

        assert_eq!(build_info_of(vec![0x41; 5 * 65536]), None);
        assert_eq!(build_info_of(Vec::new()), None);
        // A module information longer than what is read back leaves the version alone.
        let oversized = record("go1.24.5", &module("example.org/main", MAX_RECORD));
        assert_eq!(build_info_of(oversized).as_deref(), Some("Go build: \"go1.24.5\""));
        let truncated = record("go1.24.5", &module("example.org/main", 8000))[..40].to_vec();
        assert_eq!(build_info_of(truncated), None);
        assert_eq!(varint_bytes(&varint(usize::MAX)), None);
    }

    /// Prints what a real binary records: `MIHOMO_BIN=/path/to/mihomo cargo test real_binary`
    #[test]
    fn show_the_information_of_a_real_binary() -> io::Result<()> {
        let Some(path) = var_os("MIHOMO_BIN").map(PathBuf::from) else {
            return Ok(());
        };
        let info = read(&mut File::open(&path)?)?;
        eprintln!("{}: {info:?}", path.display());
        Ok(())
    }
}
