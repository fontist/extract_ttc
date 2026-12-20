//! Magnus binding: the extract_ttc binary layer as a native Ruby
//! extension. `require "extract_ttc_native"` defines
//! `ExtractTtc::Native`, the Rust tier the gem routes its hot paths
//! through when it is loaded (see `lib/extract_ttc/native.rb`).
//!
//! Every function here is a port of the Ruby reference in
//! `lib/extract_ttc/true_type_collection.rb`,
//! `lib/extract_ttc/true_type_font.rb` and
//! `lib/extract_ttc/utilities/checksum_calculator.rb`. The Ruby code is
//! the algorithmic authority: the extension reproduces its byte-level
//! behaviour exactly — including `TrueTypeFont#to_file`'s habit of
//! writing checksumAdjustment at the head table's *source* offset —
//! because the two tiers must produce the same bytes.
//!
//! Malformed input is deliberately not diagnosed here. The readers
//! return `nil` when the bytes on the stream are not a complete
//! structure, and the Ruby layer hands the stream to the reference
//! reader instead, so both tiers raise the reference's own errors.

mod bytes;
mod checksum;
mod collection;
mod font;

use std::collections::HashMap;

use magnus::{function, method, prelude::*, Error, RArray, RHash, RString, Ruby, Value};

use crate::bytes::Tag;

/// How much to ask a Ruby IO for at a time. `numFonts` is an untrusted
/// uint32: asking for `4 * numFonts` in one go would let a corrupt
/// header size the allocation, so the stream is drained in slices and a
/// short read ends it — which is what the reference reader's
/// field-at-a-time loop does.
const READ_CHUNK: usize = 64 * 1024;

fn runtime_error(message: impl std::fmt::Display) -> Error {
    let ruby = Ruby::get().expect("Ruby VM available in extension calls");
    Error::new(ruby.exception_runtime_error(), message.to_string())
}

fn tag_error() -> Error {
    runtime_error("table tag must be 4 bytes")
}

/// Read `len` bytes from a Ruby IO. `None` when the stream ends first.
fn read_bytes(io: Value, len: usize) -> Result<Option<Vec<u8>>, Error> {
    let mut buf = Vec::new();
    while buf.len() < len {
        let want = (len - buf.len()).min(READ_CHUNK) as i64;
        let chunk: Option<RString> = io.funcall("read", (want,))?;
        match chunk {
            Some(chunk) if !chunk.is_empty() => {
                let bytes = chunk.to_bytes();
                buf.extend_from_slice(&bytes);
            }
            // End of stream: the caller falls back to the reference
            // reader, which raises.
            _ => return Ok(None),
        }
    }
    Ok(Some(buf))
}

/// `ExtractTtc::Native.detect(data) -> bool` — whether `data` is a
/// TrueType Collection with at least one font.
fn detect(data: RString) -> bool {
    collection::detect(&data.to_bytes())
}

/// `ExtractTtc::Native::CollectionHeader` — the TTC header fields of
/// `ExtractTtc::TrueTypeCollection`, returned by `read_collection`.
#[magnus::wrap(class = "ExtractTtc::Native::CollectionHeader", free_immediately, size)]
struct CollectionHeader {
    tag: String,
    major_version: u16,
    minor_version: u16,
    num_fonts: u32,
    font_offsets: Vec<u32>,
}

impl CollectionHeader {
    fn tag(&self) -> String {
        self.tag.clone()
    }

    fn major_version(&self) -> u16 {
        self.major_version
    }

    fn minor_version(&self) -> u16 {
        self.minor_version
    }

    fn num_fonts(&self) -> u32 {
        self.num_fonts
    }

    fn font_offsets(ruby: &Ruby, rb_self: &Self) -> RArray {
        ruby.ary_from_iter(rb_self.font_offsets.iter().copied())
    }
}

/// `ExtractTtc::Native::SfntHeader` — the offset table fields of
/// `ExtractTtc::OffsetTable`.
#[derive(Clone, Copy)]
#[magnus::wrap(class = "ExtractTtc::Native::SfntHeader", free_immediately, size)]
struct SfntHeader {
    sfnt_version: u32,
    num_tables: u16,
    search_range: u16,
    entry_selector: u16,
    range_shift: u16,
}

impl SfntHeader {
    fn sfnt_version(&self) -> u32 {
        self.sfnt_version
    }

    fn num_tables(&self) -> u16 {
        self.num_tables
    }

    fn search_range(&self) -> u16 {
        self.search_range
    }

    fn entry_selector(&self) -> u16 {
        self.entry_selector
    }

    fn range_shift(&self) -> u16 {
        self.range_shift
    }
}

/// `ExtractTtc::Native::TableRecord` — one table directory entry
/// (`ExtractTtc::TableDirectory`).
#[derive(Clone)]
#[magnus::wrap(class = "ExtractTtc::Native::TableRecord", free_immediately, size)]
struct TableRecord {
    tag: String,
    checksum: u32,
    offset: u32,
    table_length: u32,
}

impl TableRecord {
    fn tag(&self) -> String {
        self.tag.clone()
    }

    fn checksum(&self) -> u32 {
        self.checksum
    }

    fn offset(&self) -> u32 {
        self.offset
    }

    fn table_length(&self) -> u32 {
        self.table_length
    }
}

/// `ExtractTtc::Native::FontDirectory` — the offset table and table
/// directory of `ExtractTtc::TrueTypeFont`, returned by
/// `read_font_directory`.
#[magnus::wrap(class = "ExtractTtc::Native::FontDirectory", free_immediately, size)]
struct FontDirectory {
    header: SfntHeader,
    tables: Vec<TableRecord>,
}

impl FontDirectory {
    fn header(&self) -> SfntHeader {
        self.header
    }

    fn tables(ruby: &Ruby, rb_self: &Self) -> Result<RArray, Error> {
        let array = ruby.ary_new_capa(rb_self.tables.len());
        for table in &rb_self.tables {
            array.push(table.clone())?;
        }
        Ok(array)
    }
}

/// `ExtractTtc::Native.read_collection(io) -> CollectionHeader | nil` —
/// the TTC header from `io`, consuming exactly the bytes the reference
/// reader consumes (`12 + 4 * numFonts`) and leaving `io` positioned
/// after them.
///
/// The header carries the `ExtractTtc::TrueTypeCollection` fields
/// (`tag`, `major_version`, `minor_version`, `num_fonts`,
/// `font_offsets`).
fn read_collection(io: Value) -> Result<Option<CollectionHeader>, Error> {
    let Some(preamble) = read_bytes(io, collection::PREAMBLE_LEN)? else {
        return Ok(None);
    };
    // A stream that is not a collection is the reference reader's to
    // reject (it raises on the tag assert).
    let Some(num_fonts) = collection::preamble_num_fonts(&preamble) else {
        return Ok(None);
    };
    let Some(offsets_len) = collection::offsets_len(num_fonts) else {
        return Ok(None);
    };
    let Some(offsets) = read_bytes(io, offsets_len)? else {
        return Ok(None);
    };

    let mut data = preamble;
    data.extend_from_slice(&offsets);
    let Some(parsed) = collection::parse(&data) else {
        return Ok(None);
    };

    Ok(Some(CollectionHeader {
        tag: String::from_utf8_lossy(&collection::TTC_TAG).into_owned(),
        major_version: parsed.major_version,
        minor_version: parsed.minor_version,
        num_fonts: parsed.num_fonts(),
        font_offsets: parsed.font_offsets,
    }))
}

/// `ExtractTtc::Native.read_font_directory(io) -> FontDirectory | nil` —
/// a TTF offset table and table directory from `io`'s current position,
/// consuming exactly `12 + 16 * numTables` bytes.
///
/// The directory carries the `ExtractTtc::TrueTypeFont` fields: a
/// `SfntHeader` (`sfnt_version`, `num_tables`, `search_range`,
/// `entry_selector`, `range_shift`) and one `TableRecord` (`tag`,
/// `checksum`, `offset`, `table_length`) per table.
fn read_font_directory(io: Value) -> Result<Option<FontDirectory>, Error> {
    let Some(preamble) = read_bytes(io, font::OFFSET_TABLE_LEN)? else {
        return Ok(None);
    };
    let Some(num_tables) = font::preamble_num_tables(&preamble) else {
        return Ok(None);
    };
    let Some(directory) = read_bytes(io, font::directory_len(num_tables))? else {
        return Ok(None);
    };

    let mut data = preamble;
    data.extend_from_slice(&directory);
    let Some((header, tables)) = font::parse_directory(&data) else {
        return Ok(None);
    };

    let header = SfntHeader {
        sfnt_version: header.sfnt_version,
        num_tables: header.num_tables,
        search_range: header.search_range,
        entry_selector: header.entry_selector,
        range_shift: header.range_shift,
    };
    let tables = tables
        .iter()
        .map(|table| TableRecord {
            tag: String::from_utf8_lossy(&table.tag).into_owned(),
            checksum: table.checksum,
            offset: table.offset,
            table_length: table.table_length,
        })
        .collect();

    Ok(Some(FontDirectory { header, tables }))
}

/// `ExtractTtc::Native.checksum(data) -> Integer` — the TrueType
/// checksum of `data` (`ChecksumCalculator.calculate_checksum_from_io`).
fn calculate_checksum(data: RString) -> u32 {
    checksum::calculate(&data.to_bytes())
}

/// `ExtractTtc::Native.build_ttf(header, tables) -> String` — the bytes
/// `TrueTypeFont#to_file` writes.
///
/// `header` carries the offset table fields; `tables` is one
/// `[tag, checksum, offset, table_length, data]` entry per table
/// directory record, in directory order, where `offset` is the table's
/// offset in the *source* font and `data` is its table data (`nil` is
/// the reference's `IOError`).
fn build_ttf(header: RHash, tables: RArray) -> Result<RString, Error> {
    let ruby = Ruby::get_with(tables);
    let key = |name: &str| ruby.sym_new(name);

    let header = font::OffsetTable {
        sfnt_version: header.lookup(key("sfnt_version"))?,
        num_tables: header.lookup(key("num_tables"))?,
        search_range: header.lookup(key("search_range"))?,
        entry_selector: header.lookup(key("entry_selector"))?,
        range_shift: header.lookup(key("range_shift"))?,
    };

    let mut directory = Vec::with_capacity(tables.len());
    let mut table_data: HashMap<Tag, Option<Vec<u8>>> = HashMap::with_capacity(tables.len());
    for index in 0..tables.len() {
        let row: RArray = tables.entry(index as isize)?;
        let tag: RString = row.entry(0)?;
        let data: Option<RString> = row.entry(4)?;

        let tag_bytes = tag.to_bytes();
        let tag: Tag = (&tag_bytes[..]).try_into().map_err(|_| tag_error())?;
        // Keyed by tag, as `@table_data` is: a repeated tag resolves to
        // the last data written — including nil, which fails every entry
        // carrying the tag, as it does in the reference.
        table_data.insert(tag, data.map(|data| data.to_bytes().to_vec()));
        directory.push(font::TableDirectory {
            tag,
            checksum: row.entry(1)?,
            offset: row.entry(2)?,
            table_length: row.entry(3)?,
        });
    }

    let built = font::build_ttf(&header, &directory, &table_data)
        .map_err(|missing| Error::new(ruby.exception_io_error(), missing.message()))?;
    Ok(ruby.str_from_slice(&built))
}

#[magnus::init]
fn init(ruby: &Ruby) -> Result<(), Error> {
    // Idempotent: when the Ruby gem has already defined the module, the
    // native surface lands under it as ExtractTtc::Native.
    let parent = ruby.define_module("ExtractTtc")?;
    let module = parent.define_module("Native")?;

    let collection_header = module.define_class("CollectionHeader", ruby.class_object())?;
    collection_header.define_method("tag", method!(CollectionHeader::tag, 0))?;
    collection_header
        .define_method("major_version", method!(CollectionHeader::major_version, 0))?;
    collection_header
        .define_method("minor_version", method!(CollectionHeader::minor_version, 0))?;
    collection_header.define_method("num_fonts", method!(CollectionHeader::num_fonts, 0))?;
    collection_header.define_method("font_offsets", method!(CollectionHeader::font_offsets, 0))?;

    let sfnt_header = module.define_class("SfntHeader", ruby.class_object())?;
    sfnt_header.define_method("sfnt_version", method!(SfntHeader::sfnt_version, 0))?;
    sfnt_header.define_method("num_tables", method!(SfntHeader::num_tables, 0))?;
    sfnt_header.define_method("search_range", method!(SfntHeader::search_range, 0))?;
    sfnt_header.define_method("entry_selector", method!(SfntHeader::entry_selector, 0))?;
    sfnt_header.define_method("range_shift", method!(SfntHeader::range_shift, 0))?;

    let table_record = module.define_class("TableRecord", ruby.class_object())?;
    table_record.define_method("tag", method!(TableRecord::tag, 0))?;
    table_record.define_method("checksum", method!(TableRecord::checksum, 0))?;
    table_record.define_method("offset", method!(TableRecord::offset, 0))?;
    table_record.define_method("table_length", method!(TableRecord::table_length, 0))?;

    let font_directory = module.define_class("FontDirectory", ruby.class_object())?;
    font_directory.define_method("header", method!(FontDirectory::header, 0))?;
    font_directory.define_method("tables", method!(FontDirectory::tables, 0))?;

    module.define_module_function("detect", function!(detect, 1))?;
    module.define_module_function("read_collection", function!(read_collection, 1))?;
    module.define_module_function("read_font_directory", function!(read_font_directory, 1))?;
    module.define_module_function("checksum", function!(calculate_checksum, 1))?;
    module.define_module_function("build_ttf", function!(build_ttf, 2))?;
    Ok(())
}
