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

use magnus::{function, prelude::*, Error, RArray, RHash, RString, Ruby, Value};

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

/// `ExtractTtc::Native.read_collection(io) -> Hash | nil` — the TTC
/// header from `io`, consuming exactly the bytes the reference reader
/// consumes (`12 + 4 * numFonts`) and leaving `io` positioned after
/// them.
///
/// Returns `{tag:, major_version:, minor_version:, num_fonts:,
/// font_offsets:}` — the `ExtractTtc::TrueTypeCollection` fields.
fn read_collection(io: Value) -> Result<Option<RHash>, Error> {
    let ruby = Ruby::get_with(io);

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

    let font_offsets = ruby.ary_new();
    for offset in &parsed.font_offsets {
        font_offsets.push(*offset)?;
    }

    let hash = ruby.hash_new();
    hash.aset(
        ruby.sym_new("tag"),
        ruby.str_from_slice(&collection::TTC_TAG),
    )?;
    hash.aset(ruby.sym_new("major_version"), parsed.major_version)?;
    hash.aset(ruby.sym_new("minor_version"), parsed.minor_version)?;
    hash.aset(ruby.sym_new("num_fonts"), parsed.num_fonts())?;
    hash.aset(ruby.sym_new("font_offsets"), font_offsets)?;
    Ok(Some(hash))
}

/// `ExtractTtc::Native.read_font_directory(io) -> Hash | nil` — a TTF
/// offset table and table directory from `io`'s current position,
/// consuming exactly `12 + 16 * numTables` bytes.
///
/// Returns `{header: {sfnt_version:, num_tables:, search_range:,
/// entry_selector:, range_shift:}, tables: [{tag:, checksum:, offset:,
/// table_length:}, ...]}` — the `ExtractTtc::TrueTypeFont` fields.
fn read_font_directory(io: Value) -> Result<Option<RHash>, Error> {
    let ruby = Ruby::get_with(io);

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

    let header_hash = ruby.hash_new();
    header_hash.aset(ruby.sym_new("sfnt_version"), header.sfnt_version)?;
    header_hash.aset(ruby.sym_new("num_tables"), header.num_tables)?;
    header_hash.aset(ruby.sym_new("search_range"), header.search_range)?;
    header_hash.aset(ruby.sym_new("entry_selector"), header.entry_selector)?;
    header_hash.aset(ruby.sym_new("range_shift"), header.range_shift)?;

    let tables_ary = ruby.ary_new();
    for table in &tables {
        let entry = ruby.hash_new();
        entry.aset(ruby.sym_new("tag"), ruby.str_from_slice(&table.tag))?;
        entry.aset(ruby.sym_new("checksum"), table.checksum)?;
        entry.aset(ruby.sym_new("offset"), table.offset)?;
        entry.aset(ruby.sym_new("table_length"), table.table_length)?;
        tables_ary.push(entry)?;
    }

    let hash = ruby.hash_new();
    hash.aset(ruby.sym_new("header"), header_hash)?;
    hash.aset(ruby.sym_new("tables"), tables_ary)?;
    Ok(Some(hash))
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
    module.define_module_function("detect", function!(detect, 1))?;
    module.define_module_function("read_collection", function!(read_collection, 1))?;
    module.define_module_function("read_font_directory", function!(read_font_directory, 1))?;
    module.define_module_function("checksum", function!(calculate_checksum, 1))?;
    module.define_module_function("build_ttf", function!(build_ttf, 2))?;
    Ok(())
}
