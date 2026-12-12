# frozen_string_literal: true

require "bundler/gem_tasks"
require "rspec/core/rake_task"
require "rubocop/rake_task"

# The native Rust extension (extract_ttc_native): rake-compiler drives the
# compile, and the cross-gem dock derives the native:<platform> tasks
# from RUBY_TARGET (the parsanol flow).
require "rb_sys/extensiontask"

gemspec = Gem::Specification.load("extract_ttc.gemspec")

RbSys::ExtensionTask.new("extract_ttc_native", gemspec) do |ext|
  ext.lib_dir = "lib/extract_ttc"
end

desc "Build the source gem for the RUBY platform"
task "gem:native:any" => %w[build]

RSpec::Core::RakeTask.new(:spec)

RuboCop::RakeTask.new

task default: %i[spec rubocop]
