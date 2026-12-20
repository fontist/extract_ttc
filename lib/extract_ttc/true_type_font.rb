# frozen_string_literal: true

require "bindata"
require_relative "constants"
require_relative "native"
require_relative "utilities/checksum_calculator"

module ExtractTtc
  # TTF Offset Table structure
  class OffsetTable < BinData::Record
    endian :big
    uint32 :sfnt_version
    uint16 :num_tables
    uint16 :search_range
    uint16 :entry_selector
    uint16 :range_shift
  end

  # TTF Table Directory Entry structure
  class TableDirectory < BinData::Record
    endian :big
    string :tag, length: 4
    uint32 :checksum
    uint32 :offset
    uint32 :table_length
  end

  # TrueType Font domain object using BinData
  #
  # Represents a complete TrueType Font file using BinData's declarative
  # DSL for binary structure definition. The structure definition IS the
  # documentation, and BinData handles all low-level reading/writing.
  #
  # @example Writing a font
  #   ttc = TrueTypeCollection.from_file("Helvetica.ttc")
  #   fonts = ttc.extract_fonts
  #   fonts[0].to_file("Helvetica_0.ttf")
  #
  # @example Reading a font
  #   ttf = TrueTypeFont.from_file("font.ttf")
  #   puts ttf.header.num_tables  # => 14
  class TrueTypeFont < BinData::Record
    endian :big

    offset_table :header
    array :tables, type: :table_directory, initial_length: -> {
      header.num_tables
    }

    # Table data is stored separately since it's at variable offsets
    attr_accessor :table_data

    # Read a TrueType Font's offset table and table directory
    #
    # Consumes exactly the bytes BinData consumes (the 12-byte offset
    # table plus numTables directory entries), whichever tier decodes
    # them. Anything malformed is handed to BinData — the reference
    # reader — so a short directory still raises EOFError on both tiers.
    # A stream that cannot rewind is BinData's too: handing the bytes
    # back needs a seek.
    #
    # @param io [IO] Stream to read from, positioned at the font's offset
    # @param options [Hash] Field values, as BinData::Record.read takes
    # @return [TrueTypeFont] A new instance
    def self.read(io, options = {})
      return super unless ExtractTtc::Native.available?
      return super unless io.respond_to?(:pos) && io.respond_to?(:seek)

      start = io.pos
      directory = ExtractTtc::Native.read_font_directory(io)
      return new(options.merge(native_fields(directory))) if directory

      io.seek(start)
      super
    end

    # The BinData field values for a native FontDirectory.
    #
    # @param directory [ExtractTtc::Native::FontDirectory]
    # @return [Hash] field values for {TrueTypeFont}
    def self.native_fields(directory)
      header = directory.header
      {
        header: {
          sfnt_version: header.sfnt_version,
          num_tables: header.num_tables,
          search_range: header.search_range,
          entry_selector: header.entry_selector,
          range_shift: header.range_shift,
        },
        tables: directory.tables.map do |table|
          {
            tag: table.tag,
            checksum: table.checksum,
            offset: table.offset,
            table_length: table.table_length,
          }
        end,
      }
    end

    # Read TrueType Font from a file
    #
    # @param path [String] Path to the TTF file
    # @return [TrueTypeFont] A new instance
    # @raise [ArgumentError] if path is nil or empty
    # @raise [Errno::ENOENT] if file does not exist
    # @raise [RuntimeError] if file format is invalid
    def self.from_file(path)
      if path.nil? || path.to_s.empty?
        raise ArgumentError,
              "path cannot be nil or empty"
      end
      raise Errno::ENOENT, "File not found: #{path}" unless File.exist?(path)

      File.open(path, "rb") do |io|
        font = read(io)
        font.read_table_data(io)
        font
      end
    rescue BinData::ValidityError, EOFError => e
      raise "Invalid TTF file: #{e.message}"
    end

    # Read TrueType Font from TTC at specific offset
    #
    # @param io [IO] Open file handle
    # @param offset [Integer] Byte offset to the font
    # @return [TrueTypeFont] A new instance
    def self.from_ttc(io, offset)
      io.seek(offset)
      font = read(io)
      font.read_table_data(io)
      font
    end

    # Read table data for all tables
    #
    # @param io [IO] Open file handle
    # @return [void]
    def read_table_data(io)
      @table_data = {}
      tables.each do |entry|
        io.seek(entry.offset)
        @table_data[entry.tag] = io.read(entry.table_length)
      end
    end

    # Write TrueType Font to a file
    #
    # Writes the complete TTF structure to disk, including proper checksum
    # calculation and table alignment.
    #
    # The Rust engine assembles the bytes when ExtractTtc::Native is
    # available — this is the gem's hot path, since the reference walks
    # the finished file a word at a time to checksum it. Both tiers write
    # identical bytes; the methods below are the reference.
    #
    # @param path [String] Path where the TTF file will be written
    # @return [Integer] Number of bytes written
    # @raise [IOError] if writing fails
    def to_file(path)
      if ExtractTtc::Native.available?
        bytes = native_bytes
        File.binwrite(path, bytes)
        return bytes.bytesize
      end

      File.open(path, "wb") do |io|
        # Write header and tables (directory)
        write_structure(io)

        # Write table data with updated offsets
        write_table_data_with_offsets(io)

        io.pos
      end

      # Update checksum adjustment in head table
      update_checksum_adjustment_in_file(path) if head_table

      File.size(path)
    end

    # Validate format correctness
    #
    # @return [Boolean] true if the TTF format is valid, false otherwise
    def valid?
      return false unless header
      return false unless tables.respond_to?(:length)
      return false unless @table_data.is_a?(Hash)
      return false if tables.length != header.num_tables
      return false unless head_table

      true
    end

    # Check if font has a specific table
    #
    # @param tag [String] The table tag to check for
    # @return [Boolean] true if table exists, false otherwise
    def has_table?(tag)
      tables.any? { |entry| entry.tag == tag }
    end

    # Find a table entry by tag
    #
    # @param tag [String] The table tag to find
    # @return [TableDirectory, nil] The table entry or nil
    def find_table_entry(tag)
      tables.find { |entry| entry.tag == tag }
    end

    # Get the head table entry
    #
    # @return [TableDirectory, nil] The head table entry or nil
    def head_table
      find_table_entry(Constants::HEAD_TAG)
    end

    private

    # The file as a binary String, on the Rust tier.
    #
    # Table data travels as binary Strings and each directory entry as
    # [tag, checksum, offset, table_length, data] — the record's own
    # fields, in field order. Note that `offset` is the table's offset in
    # the *source* font: the reference's checksum adjustment is written
    # there, so the extension has to see it too.
    #
    # @return [String] The bytes TrueTypeFont#to_file writes
    # @raise [IOError] if a table's data is missing
    def native_bytes
      ExtractTtc::Native.build_ttf(
        {
          sfnt_version: header.sfnt_version.to_i,
          num_tables: header.num_tables.to_i,
          search_range: header.search_range.to_i,
          entry_selector: header.entry_selector.to_i,
          range_shift: header.range_shift.to_i,
        },
        tables.map do |entry|
          [entry.tag.to_s, entry.checksum.to_i, entry.offset.to_i,
           entry.table_length.to_i, @table_data[entry.tag]]
        end,
      )
    end

    # Write the structure (header + table directory) to IO
    #
    # @param io [IO] Open file handle
    # @return [void]
    def write_structure(io)
      # Write header
      header.write(io)

      # Write table directory with placeholder offsets
      tables.each do |entry|
        io.write(entry.tag)
        io.write([entry.checksum].pack("N"))
        io.write([0].pack("N")) # Placeholder offset
        io.write([entry.table_length].pack("N"))
      end
    end

    # Write table data and update offsets in directory
    #
    # @param io [IO] Open file handle
    # @return [void]
    def write_table_data_with_offsets(io)
      tables.each_with_index do |entry, index|
        # Record current position
        current_position = io.pos

        # Write table data
        data = @table_data[entry.tag]
        raise IOError, "Missing table data for tag '#{entry.tag}'" if data.nil?

        io.write(data)

        # Add padding to align to 4-byte boundary
        padding = (Constants::TABLE_ALIGNMENT - (io.pos % Constants::TABLE_ALIGNMENT)) % Constants::TABLE_ALIGNMENT
        io.write("\x00" * padding) if padding.positive?

        # Zero out checksumAdjustment field in head table
        if entry.tag == Constants::HEAD_TAG
          current_pos = io.pos
          io.seek(current_position + 8)
          io.write([0].pack("N"))
          io.seek(current_pos)
        end

        # Update offset in table directory
        # Table directory starts at byte 12, each entry is 16 bytes
        # Offset field is at byte 8 within each entry
        directory_offset_position = 12 + (index * 16) + 8
        current_pos = io.pos
        io.seek(directory_offset_position)
        io.write([current_position].pack("N"))
        io.seek(current_pos)
      end
    end

    # Update checksumAdjustment field in head table
    #
    # @param path [String] Path to the TTF file
    # @return [void]
    def update_checksum_adjustment_in_file(path)
      # Calculate file checksum
      checksum = Utilities::ChecksumCalculator.calculate_file_checksum(path)

      # Calculate adjustment
      adjustment = Utilities::ChecksumCalculator.calculate_adjustment(checksum)

      # Find head table position
      head_entry = head_table
      return unless head_entry

      # Write adjustment to head table (offset 8 within head table)
      File.open(path, "r+b") do |io|
        io.seek(head_entry.offset + 8)
        io.write([adjustment].pack("N"))
      end
    end
  end
end
