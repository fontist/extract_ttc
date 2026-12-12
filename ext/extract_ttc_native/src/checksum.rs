//! Port of `lib/extract_ttc/utilities/checksum_calculator.rb`.
//!
//! The TrueType/OpenType checksum: the sum of every big-endian uint32 in
//! the data, zero-padded to a 4-byte boundary and masked to 32 bits.

use crate::bytes::read_u32;

/// `ExtractTtc::Constants::CHECKSUM_ADJUSTMENT_MAGIC`.
pub const CHECKSUM_ADJUSTMENT_MAGIC: u32 = 0xB1B0_AFBA;

/// `ChecksumCalculator.calculate_checksum_from_io` — the whole buffer's
/// uint32 checksum. The Ruby reader walks the stream 4 bytes at a time
/// and pads the last chunk with zeros; `chunks` does the same here.
pub fn calculate(data: &[u8]) -> u32 {
    data.chunks(4).fold(0_u32, |sum, chunk| {
        let value = match chunk.len() {
            4 => read_u32(chunk, 0).expect("4 bytes"),
            // Pad with zeros, exactly as the reference does.
            n => {
                let mut padded = [0_u8; 4];
                padded[..n].copy_from_slice(chunk);
                u32::from_be_bytes(padded)
            }
        };
        sum.wrapping_add(value)
    })
}

/// `ChecksumCalculator.calculate_adjustment` — the value stored in the
/// 'head' table's checksumAdjustment field:
/// `CHECKSUM_ADJUSTMENT_MAGIC - file_checksum`, masked to 32 bits.
pub fn adjustment(file_checksum: u32) -> u32 {
    CHECKSUM_ADJUSTMENT_MAGIC.wrapping_sub(file_checksum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_big_endian_words() {
        // 0x00000001 + 0x00000002 = 3
        assert_eq!(calculate(&[0, 0, 0, 1, 0, 0, 0, 2]), 3);
    }

    #[test]
    fn pads_a_trailing_partial_word_with_zeros() {
        assert_eq!(calculate(&[0, 0, 1]), 0x0000_0100);
        assert_eq!(calculate(&[0]), 0);
        assert_eq!(calculate(&[]), 0);
    }

    #[test]
    fn wraps_at_32_bits() {
        // 0xFFFFFFFF + 0x00000001 = 0
        assert_eq!(calculate(&[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 1]), 0);
    }

    #[test]
    fn adjustment_is_the_magic_minus_the_checksum() {
        assert_eq!(adjustment(0x0000_0001), CHECKSUM_ADJUSTMENT_MAGIC - 1);
        assert_eq!(adjustment(0xB1B0_AFBA), 0);
        assert_eq!(adjustment(0xFFFF_FFFF), 0xB1B0_AFBB);
    }
}
