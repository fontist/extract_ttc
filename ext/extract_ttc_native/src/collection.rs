//! Port of `lib/extract_ttc/true_type_collection.rb` — the TrueType
//! Collection header.
//!
//! ```text
//! tag          'ttcf'      4 bytes
//! majorVersion uint16      2 bytes
//! minorVersion uint16      2 bytes
//! numFonts     uint32      4 bytes
//! offsets      uint32[]    numFonts entries
//! ```

use crate::bytes::{read_u16, read_u32, Tag};

/// `ExtractTtc::Constants::TTC_TAG`.
pub const TTC_TAG: Tag = *b"ttcf";

/// The fixed part of the header: everything before the offsets array.
pub const PREAMBLE_LEN: usize = 12;

/// One parsed TrueType Collection header.
#[derive(Debug, PartialEq, Eq)]
pub struct Collection {
    pub major_version: u16,
    pub minor_version: u16,
    pub font_offsets: Vec<u32>,
}

impl Collection {
    /// `TrueTypeCollection#num_fonts` — the reference record's numFonts
    /// field, which by construction always equals the offsets length.
    pub fn num_fonts(&self) -> u32 {
        self.font_offsets.len() as u32
    }
}

/// Whether `data` opens with the 'ttcf' tag.
pub fn is_ttcf(data: &[u8]) -> bool {
    data.starts_with(&TTC_TAG)
}

/// numFonts out of the 12-byte preamble, which is the field that tells
/// the reader how much of the stream the offsets array needs.
///
/// `None` unless `data` is a complete 'ttcf' preamble — a stream that
/// starts with anything else is left to the reference reader, which
/// raises on the tag assert.
pub fn preamble_num_fonts(data: &[u8]) -> Option<u32> {
    if !is_ttcf(data) || data.len() < PREAMBLE_LEN {
        return None;
    }
    read_u32(data, 8)
}

/// The byte length of the offsets array that follows the preamble.
pub fn offsets_len(num_fonts: u32) -> Option<usize> {
    usize::try_from(num_fonts)
        .ok()?
        .checked_mul(size_of::<u32>())
}

/// `TrueTypeCollection.read` — decode a header from `data`, which must
/// carry the `PREAMBLE_LEN + 4 * numFonts` bytes the reference reader
/// consumes (anything after them is ignored).
///
/// `None` when the bytes are not a complete header: the caller then
/// hands the stream to the reference reader so both tiers raise the
/// same error (a wrong tag is a `BinData::ValidityError`, a short
/// header an `EOFError`).
pub fn parse(data: &[u8]) -> Option<Collection> {
    let num_fonts = preamble_num_fonts(data)?;
    let offsets_len = offsets_len(num_fonts)?;
    let offsets = data.get(PREAMBLE_LEN..PREAMBLE_LEN.checked_add(offsets_len)?)?;

    Some(Collection {
        major_version: read_u16(data, 4)?,
        minor_version: read_u16(data, 6)?,
        font_offsets: offsets
            .chunks_exact(size_of::<u32>())
            .map(|word| read_u32(word, 0).expect("4 bytes"))
            .collect(),
    })
}

/// Whether `data` is a TrueType Collection: a complete header carrying
/// at least one font (`TrueTypeCollection#valid?` on a parsed record).
pub fn detect(data: &[u8]) -> bool {
    parse(data).is_some_and(|collection| collection.num_fonts() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(major: u16, minor: u16, offsets: &[u32]) -> Vec<u8> {
        let mut data = TTC_TAG.to_vec();
        data.extend_from_slice(&major.to_be_bytes());
        data.extend_from_slice(&minor.to_be_bytes());
        data.extend_from_slice(&(offsets.len() as u32).to_be_bytes());
        for offset in offsets {
            data.extend_from_slice(&offset.to_be_bytes());
        }
        data
    }

    #[test]
    fn parses_the_header() {
        let parsed = parse(&header(2, 0, &[48, 380, 712])).expect("header");
        assert_eq!(parsed.major_version, 2);
        assert_eq!(parsed.minor_version, 0);
        assert_eq!(parsed.font_offsets, vec![48, 380, 712]);
        assert_eq!(parsed.num_fonts(), 3);
    }

    #[test]
    fn ignores_bytes_after_the_header() {
        let mut data = header(1, 0, &[12]);
        data.extend_from_slice(&[0xFF; 64]);
        assert_eq!(parse(&data).map(|c| c.num_fonts()), Some(1));
    }

    #[test]
    fn rejects_a_wrong_tag() {
        let mut data = header(1, 0, &[12]);
        data[0..4].copy_from_slice(b"OTTO");
        assert!(parse(&data).is_none());
        assert!(preamble_num_fonts(&data).is_none());
    }

    #[test]
    fn rejects_a_truncated_header() {
        assert!(parse(&[]).is_none());
        assert!(parse(b"ttcf").is_none());
        // numFonts says 2, only one offset follows.
        assert!(parse(&header(1, 0, &[1, 2])[..16]).is_none());
    }

    #[test]
    fn detects_only_a_collection_with_fonts() {
        assert!(detect(&header(1, 0, &[12])));
        assert!(!detect(&header(1, 0, &[])));
        assert!(!detect(b"OTTO"));
    }

    #[test]
    fn offsets_length_is_checked() {
        assert_eq!(offsets_len(u32::MAX), Some(17_179_869_180));
    }
}
