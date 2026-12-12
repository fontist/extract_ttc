#!/usr/bin/env ruby
# frozen_string_literal: true

# Smoke test for an installed extract_ttc gem — runs AFTER `gem install`,
# never against the source tree. The native engine is a hard requirement
# on the platform gems: the whole product is the Rust read/write path.
#
# The fixture is built here rather than fetched: a TrueType Collection is
# a handful of big-endian integers, and a self-contained smoke test cannot
# flake on a download.

require "digest"
require "open3"
require "tmpdir"

FONT_COUNT = 2
TABLES = %w[head hhea cmap].freeze
UNTOUCHED_TABLES = %w[hhea cmap].freeze

def pass(msg)
  puts "  PASS: #{msg}"
end

def fail(msg)
  puts "  FAIL: #{msg}"
  exit 1
end

def padded(data)
  data.ljust((data.bytesize + 3) / 4 * 4, "\0")
end

# The payload of one table: readable, and repeated enough to spot loss.
def payload(tag)
  padded("#{tag} table payload\x00" * 3)
end

def table_checksum(data)
  data.unpack("N*").sum & 0xFFFFFFFF
end

def directory_len
  12 + (16 * TABLES.length)
end

def font_len
  directory_len + TABLES.sum { |tag| payload(tag).bytesize }
end

# One directory entry plus its data. `base` is the font's offset inside the
# collection; the directory's offsets are absolute, as the format requires.
def font_entries(base)
  position = base + directory_len
  TABLES.map do |tag|
    data = payload(tag)
    entry = [tag, table_checksum(data), position, data.bytesize].pack("a4N3")
    position += data.bytesize
    [entry, data]
  end
end

# One font: offset table, table directory, then the table data.
def build_font(base)
  entries = font_entries(base)
  header = [0x00010000, TABLES.length, 256, 4, 64].pack("Nn4")
  directory = entries.map(&:first).join
  data = entries.map(&:last).join
  "#{header}#{directory}#{data}"
end

# A TTC of FONT_COUNT fonts: 'ttcf' header, then the fonts back to back.
def build_ttc
  header_len = 12 + (4 * FONT_COUNT)
  offsets = Array.new(FONT_COUNT) { |i| header_len + (i * font_len) }
  fonts = offsets.map { |base| build_font(base) }.join
  header = "ttcf#{[1, 0, FONT_COUNT].pack('n2N')}#{offsets.pack('N*')}"

  "#{header}#{fonts}"
end

def check_loading!
  puts "Test 1: Loading extract_ttc..."
  require "extract_ttc"
  pass "loaded extract_ttc #{ExtractTtc::VERSION}"
rescue LoadError => e
  fail "could not load extract_ttc: #{e.message}"
end

def check_native!
  puts "Test 2: Native extension availability..."
  return pass("native engine available") if ExtractTtc::Native.available?

  fail "ExtractTtc::Native is not available — the engine did not load"
end

def check_tags!(font, path)
  tags = font.tables.map { |table| table.tag.to_s }
  return if tags == TABLES

  fail "#{File.basename(path)} lost its tables (#{tags.inspect})"
end

# The tables the writer does not touch must come out byte for byte.
# (`table_data` is keyed by the directory's own tag objects, so the lookup
# goes through them, exactly as the gem's specs do.)
def check_table_data!(font, path)
  font.tables.each do |table|
    tag = table.tag.to_s
    next unless UNTOUCHED_TABLES.include?(tag)
    next if font.table_data[table.tag] == payload(tag)

    fail "#{File.basename(path)} corrupted the #{tag} table"
  end
end

def check_each_font!(written)
  written.each do |path|
    fail "#{path} was not written" unless File.size(path).positive?

    font = ExtractTtc::TrueTypeFont.from_file(path)
    check_tags!(font, path)
    check_table_data!(font, path)
  end
end

def extract_fonts!(ttc_path, out_dir)
  unless ExtractTtc::Native.detect(File.binread(ttc_path))
    fail "detect() rejected a well-formed collection"
  end

  written = ExtractTtc.extract(ttc_path, output_dir: out_dir)
  unless written.length == FONT_COUNT
    fail "expected #{FONT_COUNT} fonts, got #{written.length}"
  end

  written
end

def check_extraction!
  puts "Test 3: Extract a real TTC through the installed gem..."
  Dir.mktmpdir do |dir|
    ttc_path = File.join(dir, "Smoke.ttc")
    File.binwrite(ttc_path, build_ttc)

    written = extract_fonts!(ttc_path, File.join(dir, "out"))
    check_each_font!(written)
    pass "#{FONT_COUNT} fonts extracted, tables and table data intact"

    check_tier_parity!(ttc_path, written, File.join(dir, "pure"))
  end
rescue StandardError => e
  fail "#{e.class}: #{e.message}"
end

# `name sha256` per font, from the pure-Ruby tier: a child process, because
# the tier is chosen when the gem loads.
def pure_ruby_digests(ttc_path, out_dir)
  script = <<~RUBY
    require "digest"
    require "extract_ttc"
    rows = ExtractTtc.extract(ARGV[0], output_dir: ARGV[1]).map do |path|
      "\#{File.basename(path)} \#{Digest::SHA256.file(path).hexdigest}"
    end
    puts rows.join("\n")
  RUBY
  output, status = Open3.capture2(
    { "EXTRACT_TTC_PURE_RUBY" => "1" },
    RbConfig.ruby, "-e", script, "--", ttc_path, out_dir
  )
  fail "the pure-Ruby tier failed: #{output}" unless status.success?

  output.split("\n")
end

# The installed gem's two tiers must agree: the extension only exists to
# produce the reference's bytes faster.
def check_tier_parity!(ttc_path, written, pure_ruby_dir)
  puts "Test 4: Native and pure-Ruby tiers agree byte for byte..."
  native_rows = written.map do |path|
    "#{File.basename(path)} #{Digest::SHA256.file(path).hexdigest}"
  end
  ruby_rows = pure_ruby_digests(ttc_path, pure_ruby_dir)
  return pass("both tiers wrote identical bytes") if ruby_rows == native_rows

  fail "tiers disagree:\nnative:     #{native_rows.inspect}\n" \
       "pure-Ruby: #{ruby_rows.inspect}"
end

def check_garbage!
  Dir.mktmpdir do |dir|
    garbage = File.join(dir, "garbage.ttc")
    File.binwrite(garbage, "not a font collection at all")
    begin
      ExtractTtc.extract(garbage)
      fail "extracting garbage did not raise"
    rescue ExtractTtc::InvalidFileError
      pass "garbage input raises ExtractTtc::InvalidFileError"
    end
  end
end

def check_missing_file!
  Dir.mktmpdir do |dir|
    ExtractTtc.extract(File.join(dir, "does-not-exist.ttc"))
    fail "a missing file did not raise"
  rescue ExtractTtc::ReadFileError
    pass "missing file raises ExtractTtc::ReadFileError"
  end
end

def check_error_contract!
  puts "Test 5: Error contract..."
  check_garbage!
  check_missing_file!
rescue StandardError => e
  fail "#{e.class}: #{e.message}"
end

check_loading!
check_native!
check_extraction!
check_error_contract!

puts ""
puts "All tests passed!"
exit 0
