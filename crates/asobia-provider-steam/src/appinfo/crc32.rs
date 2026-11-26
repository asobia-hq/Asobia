//! CRC-32 for the checksums in appinfo v42 shards.
//!
//! The common CRC-32 (IEEE 802.3, the one of zlib, zip and PNG):
//! reflected polynomial `0xEDB88320`, start value and final XOR
//! `0xFFFFFFFF`. The format description does not name the variant; this
//! is the one in Valve's published Source SDK (`tier1/checksum_crc`), so
//! it is the likely one. **Not yet checked on a real v42 file** (none was
//! at hand in November 2026): if real shards all fail the check, this is
//! the first suspect.
//!
//! A few lines of our own instead of a crate: a byte table built at
//! compile time and one loop.

/// The remainder of each byte value, built at compile time.
const TABLE: [u32; 256] = build_table();

const fn build_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut byte = 0;
    while byte < 256 {
        let mut crc = byte as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[byte] = crc;
        byte += 1;
    }
    table
}

/// The CRC-32 of `bytes`.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc = TABLE[usize::from((crc as u8) ^ byte)] ^ (crc >> 8);
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::crc32;

    #[test]
    fn known_check_values() {
        // The standard check value of CRC-32 and a few more from zlib.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"a"), 0xE8B7_BE43);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }
}
