# frozen_string_literal: true

require "bindata"
require_relative "constants"
require_relative "native"

module ExtractTtc
  # TrueType Collection domain object using BinData
  #
  # Represents a complete TrueType Collection file using BinData's declarative
  # DSL for binary structure definition. The structure definition IS the
  # documentation, and BinData handles all low-level reading/writing.
  #
  # The record is filled by the Rust engine when ExtractTtc::Native is
  # available, and by BinData otherwise; either way the fields and the
  # errors are the reference implementation's.
  #
  # @example Reading and extracting fonts
  #   File.open("Helvetica.ttc", "rb") do |io|
  #     ttc = TrueTypeCollection.read(io)
  #     puts ttc.num_fonts  # => 6
  #     fonts = ttc.extract_fonts(io)  # => [TrueTypeFont, TrueTypeFont, ...]
  #   end
  class TrueTypeCollection < BinData::Record
    endian :big

    string :tag, length: 4, assert: "ttcf"
    uint16 :major_version
    uint16 :minor_version
    uint32 :num_fonts
    array :font_offsets, type: :uint32, initial_length: :num_fonts

    # Read a TrueType Collection from a stream
    #
    # Consumes exactly the bytes BinData consumes (the 12-byte preamble
    # plus numFonts offsets), whichever tier decodes them. Anything
    # malformed is handed to BinData — the reference reader — so a wrong
    # tag still raises BinData::ValidityError and a short header
    # EOFError on both tiers. A stream that cannot rewind is BinData's
    # too: handing the bytes back needs a seek.
    #
    # @param io [IO] Stream to read from
    # @param options [Hash] Field values, as BinData::Record.read takes
    # @return [TrueTypeCollection] A new instance
    def self.read(io, options = {})
      return super unless ExtractTtc::Native.available?
      return super unless io.respond_to?(:pos) && io.respond_to?(:seek)

      start = io.pos
      header = ExtractTtc::Native.read_collection(io)
      return new(options.merge(native_fields(header))) if header

      io.seek(start)
      super
    end

    # The BinData field values for a native CollectionHeader.
    #
    # @param header [ExtractTtc::Native::CollectionHeader]
    # @return [Hash] field values for {TrueTypeCollection}
    def self.native_fields(header)
      {
        tag: header.tag,
        major_version: header.major_version,
        minor_version: header.minor_version,
        num_fonts: header.num_fonts,
        font_offsets: header.font_offsets,
      }
    end

    # Read TrueType Collection from a file
    #
    # @param path [String] Path to the TTC file
    # @return [TrueTypeCollection] A new instance
    # @raise [ArgumentError] if path is nil or empty
    # @raise [Errno::ENOENT] if file does not exist
    # @raise [RuntimeError] if file format is invalid
    def self.from_file(path)
      if path.nil? || path.to_s.empty?
        raise ArgumentError,
              "path cannot be nil or empty"
      end
      raise Errno::ENOENT, "File not found: #{path}" unless File.exist?(path)

      File.open(path, "rb") { |io| read(io) }
    rescue BinData::ValidityError => e
      raise "Invalid TTC file: #{e.message}"
    rescue EOFError => e
      raise "Invalid TTC file: unexpected end of file - #{e.message}"
    end

    # Extract fonts as TrueTypeFont objects
    #
    # Reads each font from the TTC file and returns them as TrueTypeFont objects.
    #
    # @param io [IO] Open file handle to read fonts from
    # @return [Array<TrueTypeFont>] Array of font objects
    def extract_fonts(io)
      require_relative "true_type_font"

      font_offsets.map do |offset|
        TrueTypeFont.from_ttc(io, offset)
      end
    end

    # Validate format correctness
    #
    # @return [Boolean] true if the format is valid, false otherwise
    def valid?
      tag == Constants::TTC_TAG && num_fonts.positive? && font_offsets.length == num_fonts
    rescue StandardError
      false
    end

    # Get the TTC version as a single integer
    #
    # @return [Integer] Version number (e.g., 0x00010000 for version 1.0)
    def version
      (major_version << 16) | minor_version
    end
  end
end
