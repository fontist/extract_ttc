//! Big-endian primitives shared by the format modules.
//!
//! TrueType Collection and TrueType Font structures are big-endian
//! throughout — `endian :big` on every BinData record in the Ruby
//! reference (`lib/extract_ttc/true_type_collection.rb`,
//! `lib/extract_ttc/true_type_font.rb`).

/// A 4-byte structure tag ('ttcf', 'head', …) carried as raw bytes.
pub type Tag = [u8; 4];

/// Read a big-endian u16 at `at`. `None` when the bytes are not there.
pub fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at + 2)?;
    Some(u16::from_be_bytes(bytes.try_into().expect("2 bytes")))
}

/// Read a big-endian u32 at `at`. `None` when the bytes are not there.
pub fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at + 4)?;
    Some(u32::from_be_bytes(bytes.try_into().expect("4 bytes")))
}

/// Read a 4-byte tag at `at`. `None` when the bytes are not there.
pub fn read_tag(data: &[u8], at: usize) -> Option<Tag> {
    let bytes = data.get(at..at + 4)?;
    Some(bytes.try_into().expect("4 bytes"))
}

/// Write `value` big-endian at `at`, zero-filling any gap.
///
/// Mirrors `IO#seek` + `IO#write` on a file: seeking past the end and
/// writing leaves zeros in between. `TrueTypeFont#to_file` relies on
/// that twice (the head-table patch and the checksum adjustment).
pub fn write_u32_at(buf: &mut Vec<u8>, at: usize, value: u32) {
    if at + 4 > buf.len() {
        buf.resize(at + 4, 0);
    }
    buf[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_big_endian_values() {
        let data = [0x00, 0x01, 0x00, 0x00, 0xFF, 0xEE];
        assert_eq!(read_u32(&data, 0), Some(0x0001_0000));
        assert_eq!(read_u16(&data, 4), Some(0xFFEE));
        assert_eq!(read_u16(&data, 5), None);
    }

    #[test]
    fn writes_past_the_end_zero_filling() {
        let mut buf = vec![1, 2, 3];
        write_u32_at(&mut buf, 4, 0xAB);
        assert_eq!(buf, vec![1, 2, 3, 0, 0, 0, 0, 0xAB]);
    }
}
