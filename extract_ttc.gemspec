require_relative "lib/extract_ttc/version"

Gem::Specification.new do |spec|
  spec.name          = "extract_ttc"
  spec.version       = ExtractTtc::VERSION
  spec.authors       = ["Ribose Inc."]
  spec.email         = ["operations@ribose.com"]

  spec.summary       = "Extract TTC file to TTF files, accelerated by a Rust native extension"
  spec.description   = <<~DESC
    extract_ttc extracts the TrueType fonts out of a TrueType Collection
    (.ttc) file and writes each one as a standalone .ttf. On CRuby the
    binary layer — the TTC/TTF readers, the checksum, and the writer —
    runs on a Rust native extension (precompiled per platform, or compiled
    at install via rb-sys); every other engine, and EXTRACT_TTC_PURE_RUBY=1,
    falls back to the pure-Ruby implementation, with identical output.
  DESC
  spec.homepage      = "https://github.com/fontist/extract_ttc"
  spec.license       = "BSD-3-Clause"
  spec.required_ruby_version = Gem::Requirement.new(">= 2.7.0")

  spec.metadata["homepage_uri"]    = spec.homepage
  spec.metadata["source_code_uri"] = "https://github.com/fontist/extract_ttc"
  spec.metadata["changelog_uri"]   = "https://github.com/fontist/extract_ttc"

  # The Rust extension (rb-sys/magnus) defines ExtractTtc::Native.
  spec.extensions = ["ext/extract_ttc_native/extconf.rb"]

  # Specify which files should be added to the gem when it is released.
  spec.files = Dir.glob("{lib,exe,sig,ext}/**/*") + %w[
    README.adoc
    LICENSE.adoc
    Cargo.toml
    Cargo.lock
  ]
  spec.files.reject! { |f| File.directory?(f) }
  # Build residue: cargo's target directory and the extconf leftovers.
  spec.files.reject! { |f| f.include?("/target/") || f.start_with?("target/") }
  spec.files.reject! { |f| f.end_with?("mkmf.log", "/Makefile") }
  # Compiled artifacts never ship in the source gem: rake-compiler
  # stages the extension into the platform gems.
  spec.files.reject! { |f| f =~ /\.(dll|so|dylib|lib|bundle|o|obj)\Z/ }
  spec.bindir        = "exe"
  spec.executables   = spec.files.grep(%r{^exe/}) { |f| File.basename(f) }
  spec.require_paths = ["lib"]

  spec.add_dependency "bindata", "~> 3.0.1"
  spec.add_dependency "paint", "~> 2.0"
  spec.add_dependency "thor", "~> 1.4"
  # Build dependency of the native extension (extconf requires
  # rb_sys/mkmf at source-gem install time).
  spec.add_dependency "rb_sys", "~> 0.9.130"

  spec.metadata["rubygems_mfa_required"] = "true"
end
