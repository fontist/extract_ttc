# frozen_string_literal: true

require "spec_helper"
require "digest"
require "json"
require "open3"
require "stringio"
require "tempfile"
require "tmpdir"

RSpec.describe ExtractTtc::Native do
  let(:fixture_path) { File.expand_path("../fixtures/Helvetica.ttc", __dir__) }
  let(:fixture) { File.binread(fixture_path) }

  def native_available?
    ExtractTtc::Native.available?
  end

  # The reference reader: BinData's own, reached through the instance
  # method the routing never touches.
  def reference_collection(io)
    ExtractTtc::TrueTypeCollection.new.read(io)
  end

  def reference_font(io, offset)
    font = ExtractTtc::TrueTypeFont.new
    io.seek(offset)
    font.read(io)
    font.read_table_data(io)
    font
  end

  # SHA-256 of every font this process's tier extracts.
  def digests_of_extraction(path)
    Dir.mktmpdir do |dir|
      ExtractTtc.extract(path, output_dir: dir).map do |written|
        [File.basename(written), Digest::SHA256.file(written).hexdigest]
      end
    end
  end

  # The same, on the pure-Ruby tier: a child process, because the tier is
  # chosen when the gem loads.
  def digests_of_pure_ruby_extraction(path)
    Dir.mktmpdir do |dir|
      script = <<~RUBY
        require "digest"
        require "extract_ttc"
        extracted = ExtractTtc.extract(ARGV[0], output_dir: ARGV[1])
        rows = extracted.map do |written|
          [File.basename(written), Digest::SHA256.file(written).hexdigest]
        end
        puts rows.to_json
      RUBY
      output, status = Open3.capture2(
        { "EXTRACT_TTC_PURE_RUBY" => "1" },
        RbConfig.ruby, "-rjson", "-e", script, "--", path, dir
      )
      raise "pure-Ruby tier failed: #{output}" unless status.success?

      JSON.parse(output)
    end
  end

  describe ".available?" do
    it "probes the engine without raising" do
      expect { native_available? }.not_to raise_error
    end
  end

  describe ".detect" do
    it "agrees with the reference reader on the fixture" do
      skip "the native extension is not built" unless native_available?

      expect(described_class.detect(fixture)).to be true
    end

    it "rejects what the reference reader rejects" do
      skip "the native extension is not built" unless native_available?

      expect(described_class.detect("")).to be false
      expect(described_class.detect("ttcf")).to be false
      expect(described_class.detect("OTTO")).to be false
      # A well-formed header carrying no fonts.
      empty = "ttcf\x00\x01\x00\x00\x00\x00\x00\x00\x00"
      expect(described_class.detect(empty)).to be false
    end
  end

  describe ".checksum" do
    it "matches the reference calculator" do
      skip "the native extension is not built" unless native_available?

      reference = ExtractTtc::Utilities::ChecksumCalculator
        .calculate_file_checksum(fixture_path)
      expect(described_class.checksum(fixture)).to eq(reference)
    end

    it "pads a trailing partial word with zeros" do
      skip "the native extension is not built" unless native_available?

      expect(described_class.checksum("\x12\x34\x56\x78\x9A"))
        .to eq(0x12345678 + 0x9A000000)
      expect(described_class.checksum("")).to eq(0)
    end
  end

  describe ".read_collection" do
    it "returns the fields the reference reader reads" do
      skip "the native extension is not built" unless native_available?

      native = described_class.read_collection(StringIO.new(fixture))
      reference = reference_collection(StringIO.new(fixture))

      expect(native).to be_a(described_class::CollectionHeader)
      expect(native.tag).to eq(reference.tag.to_s)
      expect(native.major_version).to eq(reference.major_version.to_i)
      expect(native.minor_version).to eq(reference.minor_version.to_i)
      expect(native.num_fonts).to eq(reference.num_fonts.to_i)
      expect(native.font_offsets).to eq(reference.font_offsets.map(&:to_i))
    end

    it "consumes exactly the bytes the reference reader consumes" do
      skip "the native extension is not built" unless native_available?

      native_io = StringIO.new(fixture)
      described_class.read_collection(native_io)
      reference_io = StringIO.new(fixture)
      reference_collection(reference_io)

      expect(native_io.pos).to eq(reference_io.pos)
    end

    it "returns nil for what the reference reader rejects" do
      skip "the native extension is not built" unless native_available?

      expect(described_class.read_collection(StringIO.new(""))).to be_nil
      expect(described_class.read_collection(StringIO.new("ttcf"))).to be_nil
      expect(described_class.read_collection(StringIO.new("OTTO"))).to be_nil
      # numFonts says 6, one offset follows.
      short = "ttcf\x00\x01\x00\x00\x00\x00\x00\x06\x00\x00\x00\x30"
      expect(described_class.read_collection(StringIO.new(short))).to be_nil
    end
  end

  describe ".read_font_directory" do
    it "returns the directory the reference reader reads" do
      skip "the native extension is not built" unless native_available?

      offset = reference_collection(StringIO.new(fixture))
        .font_offsets[0].to_i
      native_io = StringIO.new(fixture)
      native_io.seek(offset)
      native = described_class.read_font_directory(native_io)

      reference_io = StringIO.new(fixture)
      reference = reference_font(reference_io, offset)

      expect(native).to be_a(described_class::FontDirectory)
      expect(native.header).to be_a(described_class::SfntHeader)
      expect(native.header.sfnt_version)
        .to eq(reference.header.sfnt_version.to_i)
      expect(native.header.num_tables)
        .to eq(reference.header.num_tables.to_i)
      expect(native.header.search_range)
        .to eq(reference.header.search_range.to_i)
      expect(native.header.entry_selector)
        .to eq(reference.header.entry_selector.to_i)
      expect(native.header.range_shift)
        .to eq(reference.header.range_shift.to_i)

      expect(native.tables).to all(be_a(described_class::TableRecord))
      expect(native.tables.map(&:tag))
        .to eq(reference.tables.map { |t| t.tag.to_s })

      native_rows = native.tables.map do |table|
        [table.checksum, table.offset, table.table_length]
      end
      reference_rows = reference.tables.map do |table|
        [table.checksum.to_i, table.offset.to_i, table.table_length.to_i]
      end
      expect(native_rows).to eq(reference_rows)
    end

    it "returns nil for a truncated directory" do
      skip "the native extension is not built" unless native_available?

      # numTables says 4, the stream ends after the offset table.
      truncated = [0x00010000, 4, 0, 0, 0].pack("Nn4")
      io = StringIO.new(truncated)
      expect(described_class.read_font_directory(io)).to be_nil
    end
  end

  describe ".build_ttf" do
    # The whole point of the extension: TrueTypeFont#to_file writes the
    # same bytes the reference writer writes, on the same fixture.
    it "writes the fonts the pure-Ruby tier writes, byte for byte" do
      skip "the native extension is not built" unless native_available?

      native_digests = digests_of_extraction(fixture_path)
      ruby_digests = digests_of_pure_ruby_extraction(fixture_path)

      expect(native_digests.length).to eq(6)
      expect(native_digests).to eq(ruby_digests)
    end

    it "raises the reference IOError when a table has no data" do
      font = File.open(fixture_path, "rb") do |io|
        ExtractTtc::TrueTypeCollection.read(io).extract_fonts(io)[0]
      end
      font.table_data = {}

      # The reference refuses at the first directory entry with no data.
      missing = Regexp.escape(font.tables.first.tag.to_s)
      tempfile = Tempfile.new(["missing", ".ttf"])
      expect { font.to_file(tempfile.path) }
        .to raise_error(IOError, /Missing table data for tag '#{missing}'/)
    ensure
      tempfile&.close!
    end
  end

  describe "routing" do
    it "keeps the reference errors for a non-collection" do
      skip "the native extension is not built" unless native_available?

      expect { ExtractTtc::TrueTypeCollection.read(StringIO.new("OTTO")) }
        .to raise_error(BinData::ValidityError)
      expect { ExtractTtc::TrueTypeCollection.read(StringIO.new("ttcf")) }
        .to raise_error(EOFError)
    end

    it "reads a font at a TTC offset through the public API" do
      skip "the native extension is not built" unless native_available?

      File.open(fixture_path, "rb") do |io|
        collection = ExtractTtc::TrueTypeCollection.read(io)
        offset = collection.font_offsets[0].to_i
        font = ExtractTtc::TrueTypeFont.from_ttc(io, offset)

        expect(font).to be_a(ExtractTtc::TrueTypeFont)
        expect(font.header.num_tables.to_i).to be > 0
        expect(font.tables).to all(be_a(ExtractTtc::TableDirectory))
        expect(font.table_data.keys.length).to eq(font.tables.length)
      end
    end
  end
end
