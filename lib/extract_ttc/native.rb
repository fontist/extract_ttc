# frozen_string_literal: true

module ExtractTtc
  # The Rust engine tier: the gem's own native extension
  # (ext/extract_ttc_native, built by rb-sys at install — or precompiled
  # in the platform gems). When present, the binary layer — the TTC/TTF
  # readers, the checksum, and the writer behind
  # TrueTypeFont#to_file — runs at native speed; when absent (non-CRuby
  # engines, EXTRACT_TTC_PURE_RUBY=1, or a skipped build), everything
  # falls back to the pure-Ruby implementation transparently, with the
  # same results.
  #
  # The magnus extension defines the ExtractTtc::Native module itself —
  # this file only REOPENS it for the availability probe, so load order
  # never matters.
  module Native
    class << self
      # Whether the Rust engine is loaded and usable. Probed once.
      # EXTRACT_TTC_PURE_RUBY=1 forces the pure-Ruby reader at runtime,
      # exactly as the build-time gate skips the extension.
      def available?
        return false if ENV["EXTRACT_TTC_PURE_RUBY"] == "1"
        return @available unless @available.nil?

        @available = begin
          # Cross-built platform gems stage one binary per Ruby ABI
          # (lib/extract_ttc/<major>.<minor>/extract_ttc_native.so);
          # source installs compile a single binary directly under
          # lib/extract_ttc/.
          begin
            abi = RUBY_VERSION.split(".")[0, 2].join(".")
            require "extract_ttc/#{abi}/extract_ttc_native"
          rescue LoadError
            require "extract_ttc/extract_ttc_native"
          end
          defined?(ExtractTtc::Native.read_collection) ? true : false
        rescue LoadError
          false
        end
      end
    end
  end
end
