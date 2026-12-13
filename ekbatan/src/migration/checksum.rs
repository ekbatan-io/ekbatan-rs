//! Flyway's `ChecksumCalculator`: CRC-32 over a file's lines.

/// CRC-32 (ISO-HDLC: zlib's and Java's `java.util.zip.CRC32`), table-driven.
#[cfg(test)]
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    crc32_update(0, bytes)
}

/// Carries a CRC-32 over more bytes, as `CRC32.update` does.
fn crc32_update(crc: u32, bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = i as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    let mut crc = !crc;
    for &byte in bytes {
        crc = TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// A file's checksum as Flyway records it: CRC-32 over each line's UTF-8 bytes, the line
/// breaks left out (`\n`, `\r\n` and `\r` alike, as Java's `BufferedReader.readLine` splits),
/// a byte-order mark at the start dropped; kept as a signed 32-bit number, as Java's `int`.
///
/// So line endings, a last line break and empty lines change nothing; any other character does.
pub(crate) fn checksum(text: &str) -> i32 {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut crc = 0;
    for line in text.split(['\n', '\r']) {
        crc = crc32_update(crc, line.as_bytes());
    }
    crc as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_zlibs() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        // Java: new CRC32() updated with "test" gives 0xd87f7e0c.
        assert_eq!(crc32(b"test"), 0xD87F_7E0C);
    }

    /// Flyway 4.2.0's `SqlMigrationResolverSmallTest.calculateChecksum`: line endings and a last
    /// line break don't change the checksum.
    #[test]
    fn calculate_checksum() {
        assert_eq!(
            checksum("abc\ndef efg\nxyz"),
            checksum("abc\r\ndef efg\nxyz\r\n")
        );
    }

    /// What Java's `ChecksumCalculator` computes, line by line: the CRC of the lines joined.
    #[test]
    fn the_crc_of_the_lines_without_their_breaks() {
        let text = "CREATE TABLE a (x INT);\nINSERT INTO a VALUES (1);\n";
        assert_eq!(
            checksum(text),
            crc32(b"CREATE TABLE a (x INT);INSERT INTO a VALUES (1);") as i32
        );
    }

    #[test]
    fn a_byte_order_mark_and_empty_lines_change_nothing() {
        let plain = checksum("SELECT 1;\nSELECT 2;\n");
        assert_eq!(checksum("\u{feff}SELECT 1;\nSELECT 2;\n"), plain);
        assert_eq!(checksum("SELECT 1;\n\n\n\nSELECT 2;"), plain);
        assert_eq!(checksum("SELECT 1;\rSELECT 2;\r"), plain);
        // Only the first line's mark is dropped, as Flyway's BomFilter does.
        assert_ne!(checksum("SELECT 1;\n\u{feff}SELECT 2;\n"), plain);
        // Any other change counts.
        assert_ne!(checksum("SELECT 1;\nSELECT  2;\n"), plain);
        assert_ne!(checksum("SELECT 1;\nSELECT 2;\n-- note\n"), plain);
    }

    /// Lines are read as UTF-8 bytes.
    #[test]
    fn utf8_text() {
        assert_eq!(checksum("é"), crc32("é".as_bytes()) as i32);
    }

    /// A CRC with the top bit set is a negative `int`, as Java keeps it.
    #[test]
    fn a_negative_checksum() {
        assert_eq!(checksum("123456789"), 0xCBF4_3926_u32 as i32);
        assert!(checksum("123456789") < 0);
    }
}
