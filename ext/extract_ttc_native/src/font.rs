//! Port of `lib/extract_ttc/true_type_font.rb` — the TTF offset table,
//! the table directory, and the writer behind `TrueTypeFont#to_file`.
//!
//! ```text
//! OffsetTable    sfntVersion uint32, numTables uint16, searchRange uint16,
//!                entrySelector uint16, rangeShift uint16   (12 bytes)
//! TableDirectory tag char[4], checksum uint32, offset uint32,
//!                tableLength uint32                          (16 bytes)
//! ```

use std::collections::HashMap;

use crate::bytes::{read_tag, read_u16, read_u32, write_u32_at, Tag};
use crate::checksum;

/// `ExtractTtc::Constants::HEAD_TAG`.
pub const HEAD_TAG: Tag = *b"head";

/// `ExtractTtc::Constants::TABLE_ALIGNMENT`.
pub const TABLE_ALIGNMENT: usize = 4;

/// Size of the offset table (`ExtractTtc::OffsetTable`).
pub const OFFSET_TABLE_LEN: usize = 12;

/// Size of one table directory entry (`ExtractTtc::TableDirectory`).
pub const TABLE_DIRECTORY_ENTRY_LEN: usize = 16;

/// Byte offset of the `offset` field inside a table directory entry.
const ENTRY_OFFSET_FIELD: usize = 8;

/// Byte offset of `checksumAdjustment` inside the 'head' table data.
const HEAD_CHECKSUM_ADJUSTMENT: usize = 8;

/// `ExtractTtc::OffsetTable`.
#[derive(Debug, PartialEq, Eq)]
pub struct OffsetTable {
    pub sfnt_version: u32,
    pub num_tables: u16,
    pub search_range: u16,
    pub entry_selector: u16,
    pub range_shift: u16,
}

/// `ExtractTtc::TableDirectory`.
#[derive(Debug, PartialEq, Eq)]
pub struct TableDirectory {
    pub tag: Tag,
    pub checksum: u32,
    pub offset: u32,
    pub table_length: u32,
}

/// numTables out of the 12-byte offset table, which is the field that
/// tells the reader how much of the stream the directory needs.
pub fn preamble_num_tables(data: &[u8]) -> Option<u16> {
    if data.len() < OFFSET_TABLE_LEN {
        return None;
    }
    read_u16(data, 4)
}

/// The byte length of the table directory that follows the offset table.
pub fn directory_len(num_tables: u16) -> usize {
    usize::from(num_tables) * TABLE_DIRECTORY_ENTRY_LEN
}

/// `TrueTypeFont.read` — decode the offset table and the table
/// directory from `data`, which starts at the font's own offset and
/// must carry the `OFFSET_TABLE_LEN + 16 * numTables` bytes the
/// reference reader consumes.
///
/// `None` when the bytes are not a complete directory: the caller then
/// hands the stream to the reference reader, which raises its own
/// `EOFError`. Note that the directory's offsets are *source* offsets —
/// they point into the font this font was read from, and `build_ttf`
/// relies on that.
pub fn parse_directory(data: &[u8]) -> Option<(OffsetTable, Vec<TableDirectory>)> {
    let num_tables = preamble_num_tables(data)?;
    let directory = data.get(OFFSET_TABLE_LEN..OFFSET_TABLE_LEN + directory_len(num_tables))?;

    let header = OffsetTable {
        sfnt_version: read_u32(data, 0)?,
        num_tables,
        search_range: read_u16(data, 6)?,
        entry_selector: read_u16(data, 8)?,
        range_shift: read_u16(data, 10)?,
    };

    let tables = directory
        .chunks_exact(TABLE_DIRECTORY_ENTRY_LEN)
        .map(|entry| TableDirectory {
            tag: read_tag(entry, 0).expect("4 bytes"),
            checksum: read_u32(entry, 4).expect("4 bytes"),
            offset: read_u32(entry, 8).expect("4 bytes"),
            table_length: read_u32(entry, 12).expect("4 bytes"),
        })
        .collect();

    Some((header, tables))
}

/// Why `TrueTypeFont#to_file` refuses to write: the table data for a
/// directory entry is missing (`IOError` in the reference).
#[derive(Debug, PartialEq, Eq)]
pub struct MissingTableData(pub Tag);

impl MissingTableData {
    /// The reference's message: `Missing table data for tag 'head'`.
    pub fn message(&self) -> String {
        let tag = String::from_utf8_lossy(&self.0);
        format!("Missing table data for tag '{tag}'")
    }
}

/// The bytes `TrueTypeFont#to_file` writes, in the order it writes them.
///
/// `table_data` is the record's `@table_data` hash — keyed by tag, not
/// by directory index, exactly as the reference looks each entry up. A
/// `None` value is a tag whose read came back empty: the reference
/// stores that `nil` in the hash, so every entry carrying the tag fails,
/// and so does this.
pub fn build_ttf(
    header: &OffsetTable,
    tables: &[TableDirectory],
    table_data: &HashMap<Tag, Option<Vec<u8>>>,
) -> Result<Vec<u8>, MissingTableData> {
    let mut out = Vec::new();
    write_structure(&mut out, header, tables);
    write_table_data_with_offsets(&mut out, tables, table_data)?;
    update_checksum_adjustment(&mut out, tables);
    Ok(out)
}

/// `TrueTypeFont#write_structure` — the offset table, then the
/// directory with placeholder offsets.
fn write_structure(out: &mut Vec<u8>, header: &OffsetTable, tables: &[TableDirectory]) {
    out.extend_from_slice(&header.sfnt_version.to_be_bytes());
    out.extend_from_slice(&header.num_tables.to_be_bytes());
    out.extend_from_slice(&header.search_range.to_be_bytes());
    out.extend_from_slice(&header.entry_selector.to_be_bytes());
    out.extend_from_slice(&header.range_shift.to_be_bytes());

    for entry in tables {
        out.extend_from_slice(&entry.tag);
        out.extend_from_slice(&entry.checksum.to_be_bytes());
        out.extend_from_slice(&0_u32.to_be_bytes());
        out.extend_from_slice(&entry.table_length.to_be_bytes());
    }
}

/// `TrueTypeFont#write_table_data_with_offsets` — the table data in
/// directory order, 4-byte aligned, with the head table's
/// checksumAdjustment zeroed and the directory offsets patched in.
fn write_table_data_with_offsets(
    out: &mut Vec<u8>,
    tables: &[TableDirectory],
    table_data: &HashMap<Tag, Option<Vec<u8>>>,
) -> Result<(), MissingTableData> {
    for (index, entry) in tables.iter().enumerate() {
        let current_position = out.len();

        let data = table_data
            .get(&entry.tag)
            .and_then(Option::as_deref)
            .ok_or(MissingTableData(entry.tag))?;
        out.extend_from_slice(data);

        // Pad to a 4-byte boundary.
        let padding = (TABLE_ALIGNMENT - (out.len() % TABLE_ALIGNMENT)) % TABLE_ALIGNMENT;
        out.resize(out.len() + padding, 0);

        // Zero out checksumAdjustment within the head table data.
        if entry.tag == HEAD_TAG {
            write_u32_at(out, current_position + HEAD_CHECKSUM_ADJUSTMENT, 0);
        }

        // Patch this entry's offset field: the directory starts at byte
        // 12, each entry is 16 bytes, the offset field sits at byte 8.
        let directory_offset_position =
            OFFSET_TABLE_LEN + (index * TABLE_DIRECTORY_ENTRY_LEN) + ENTRY_OFFSET_FIELD;
        write_u32_at(out, directory_offset_position, current_position as u32);
    }
    Ok(())
}

/// `TrueTypeFont#update_checksum_adjustment_in_file` — write
/// `CHECKSUM_ADJUSTMENT_MAGIC - file_checksum` into the head table.
///
/// The reference seeks to `head_entry.offset + 8`, where `offset` is the
/// head table's offset **in the font this font was read from** — not the
/// offset `write_table_data_with_offsets` just patched into the new
/// directory (`lib/extract_ttc/true_type_font.rb`). Reproduced verbatim:
/// the extension exists to produce the same bytes faster, and changing
/// them would be a compatibility decision, not an optimisation. A source
/// offset past the end grows the buffer with zeros, exactly as the
/// reference's `IO#seek` + `IO#write` grows the file.
fn update_checksum_adjustment(out: &mut Vec<u8>, tables: &[TableDirectory]) {
    let Some(head) = tables.iter().find(|entry| entry.tag == HEAD_TAG) else {
        return;
    };
    let adjustment = checksum::adjustment(checksum::calculate(out));
    write_u32_at(
        out,
        head.offset as usize + HEAD_CHECKSUM_ADJUSTMENT,
        adjustment,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(num_tables: u16) -> OffsetTable {
        OffsetTable {
            sfnt_version: 0x0001_0000,
            num_tables,
            search_range: 256,
            entry_selector: 4,
            range_shift: 64,
        }
    }

    fn entry(tag: &Tag, checksum: u32, offset: u32, len: u32) -> TableDirectory {
        TableDirectory {
            tag: *tag,
            checksum,
            offset,
            table_length: len,
        }
    }

    fn font_bytes(num_tables: u16, entries: &[[u8; 4]]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&0x0001_0000_u32.to_be_bytes());
        data.extend_from_slice(&num_tables.to_be_bytes());
        data.extend_from_slice(&[0x01, 0x00, 0x00, 0x04, 0x00, 0x40]);
        for tag in entries {
            data.extend_from_slice(tag);
            data.extend_from_slice(&0x1122_3344_u32.to_be_bytes());
            data.extend_from_slice(&0x100_u32.to_be_bytes());
            data.extend_from_slice(&0x20_u32.to_be_bytes());
        }
        data
    }

    #[test]
    fn parses_the_offset_table_and_directory() {
        let data = font_bytes(2, &[*b"head", *b"cmap"]);
        let (parsed_header, tables) = parse_directory(&data).expect("directory");
        assert_eq!(parsed_header, header(2));
        assert_eq!(tables.len(), 2);
        assert_eq!(tables[0], entry(b"head", 0x1122_3344, 0x100, 0x20));
        assert_eq!(tables[1].tag, *b"cmap");
    }

    #[test]
    fn rejects_a_truncated_directory() {
        assert!(parse_directory(&[]).is_none());
        // numTables says 2, only one entry follows.
        let data = font_bytes(2, &[*b"head"]);
        assert!(parse_directory(&data).is_none());
    }

    #[test]
    fn writes_header_directory_then_aligned_data() {
        let tables = [entry(b"cmap", 0xA, 0x900, 3), entry(b"hmtx", 0xB, 0xA00, 4)];
        let data = HashMap::from([
            (*b"cmap", Some(vec![1, 2, 3])),
            (*b"hmtx", Some(vec![9; 4])),
        ]);

        let out = build_ttf(&header(2), &tables, &data).expect("built");

        // 12 bytes of offset table, 2 x 16 bytes of directory, then the
        // data: cmap padded to 4, hmtx already aligned.
        assert_eq!(out.len(), 52);
        assert_eq!(&out[0..4], &0x0001_0000_u32.to_be_bytes());
        assert_eq!(&out[4..6], &2_u16.to_be_bytes());
        assert_eq!(&out[12..16], b"cmap");
        assert_eq!(&out[36..40], &48_u32.to_be_bytes());
        // Offsets are patched to where the data landed: 44, then 48.
        assert_eq!(&out[20..24], &44_u32.to_be_bytes());
        assert_eq!(&out[44..48], &[1, 2, 3, 0]);
        assert_eq!(&out[48..52], &[9, 9, 9, 9]);
    }

    #[test]
    fn zeroes_the_head_checksum_adjustment_in_the_data() {
        // head.offset 20 puts the adjustment write at byte 28 — the first
        // word of the table data — so the buffer does not grow.
        let tables = [entry(b"head", 0xB, 20, 12)];
        let data = HashMap::from([(*b"head", Some(vec![0xFF; 12]))]);

        let out = build_ttf(&header(1), &tables, &data).expect("built");

        assert_eq!(out.len(), 40);
        // checksumAdjustment (bytes 8..12 of the head data) is zeroed.
        assert_eq!(&out[36..40], &[0, 0, 0, 0]);
        // …and the adjustment itself lands at head.offset + 8 = 28.
        let mut pre = out.clone();
        pre[28..32].copy_from_slice(&[0xFF; 4]);
        assert_eq!(
            &out[28..32],
            &checksum::adjustment(checksum::calculate(&pre)).to_be_bytes()
        );
    }

    #[test]
    fn writes_the_adjustment_at_the_head_source_offset() {
        // head.offset is the offset in the SOURCE font, not the offset the
        // writer just patched into the new directory: here it points at
        // byte 24, the head entry's own tableLength field.
        let tables = [entry(b"head", 0xB, 0x10, 4)];
        let data = HashMap::from([(*b"head", Some(vec![0x11; 4]))]);
        let out = build_ttf(&header(1), &tables, &data).expect("built");

        let mut pre = out.clone();
        pre[24..28].copy_from_slice(&4_u32.to_be_bytes());
        assert_eq!(
            &out[24..28],
            &checksum::adjustment(checksum::calculate(&pre)).to_be_bytes()
        );
    }

    #[test]
    fn grows_the_buffer_when_the_head_source_offset_is_past_the_end() {
        let tables = [entry(b"head", 0xB, 0x1000, 4)];
        let data = HashMap::from([(*b"head", Some(vec![0x11; 4]))]);
        let out = build_ttf(&header(1), &tables, &data).expect("built");

        assert_eq!(out.len(), 0x1000 + 12);
        let adjustment = u32::from_be_bytes(out[0x1008..0x100C].try_into().expect("4 bytes"));
        assert_eq!(
            adjustment,
            checksum::adjustment(checksum::calculate(&out[..0x1000]))
        );
    }

    #[test]
    fn skips_the_adjustment_when_there_is_no_head_table() {
        let tables = [entry(b"cmap", 0xA, 0x900, 4)];
        let data = HashMap::from([(*b"cmap", Some(vec![7; 4]))]);
        let out = build_ttf(&header(1), &tables, &data).expect("built");
        assert_eq!(out.len(), 32);
        assert_eq!(&out[28..32], &[7, 7, 7, 7]);
    }

    #[test]
    fn raises_when_table_data_is_missing() {
        let tables = [entry(b"head", 0xB, 0x100, 4)];
        let err = build_ttf(&header(1), &tables, &HashMap::new()).expect_err("missing table data");
        assert_eq!(err, MissingTableData(*b"head"));
        assert_eq!(err.message(), "Missing table data for tag 'head'");
    }

    #[test]
    fn a_nil_entry_fails_every_entry_carrying_the_tag() {
        // The reference's `@table_data[tag] = io.read(len)` stores the nil
        // when a read comes back empty, so a repeated tag loses the data of
        // every entry that carries it.
        let tables = [entry(b"cmap", 0xA, 0x100, 4), entry(b"cmap", 0xA, 0x104, 4)];
        let data = HashMap::from([(*b"cmap", None)]);
        let err = build_ttf(&header(2), &tables, &data).expect_err("missing table data");
        assert_eq!(err, MissingTableData(*b"cmap"));
    }

    #[test]
    fn a_repeated_tag_writes_the_last_data_for_every_entry() {
        let tables = [entry(b"cmap", 0xA, 0x100, 4), entry(b"cmap", 0xA, 0x104, 4)];
        let data = HashMap::from([(*b"cmap", Some(vec![7; 4]))]);
        let out = build_ttf(&header(2), &tables, &data).expect("built");

        // 12 bytes of offset table, 2 x 16 bytes of directory, then the
        // same four bytes twice.
        assert_eq!(out.len(), 52);
        assert_eq!(&out[44..52], &[7; 8]);
    }
}
