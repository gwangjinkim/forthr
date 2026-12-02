#!/usr/bin/env ruby
require 'csv'
require 'tmpdir'
require_relative 'support'

CHECKSUMS = {
  'filter' => '1047520', 'fnv1a' => '377621026472220549',
  'crc32' => '2220358034', 'lookup' => '1216060449'
}.freeze
FILTER_TRIAL = <<~FORTH.freeze
  : FILTER-TRIAL
    0 %d 0 ?DO 64 BENCH-OPAQUE filter-batch BENCH-OPAQUE%s + LOOP ;
FORTH
FILTER_TIMING = <<~FORTH.freeze
  : MAIN
    64 BENCH-OPAQUE filter-batch 1047520 <> IF -1 THROW THEN
    9 0 ?DO
      UTIME 2>R FILTER-TRIAL UTIME 2R> D-
      ." filter " D. U. CR
    LOOP ;
FORTH
PFORTH_TIMING = <<~FORTH.freeze
  : MAIN
    64 filter-batch 1047520 <> IF -1 THROW THEN
    9 0 ?DO
      ." START filter " I . CR FLUSHEMIT
      FILTER-TRIAL
      ." END filter " I . U. CR FLUSHEMIT
    LOOP ;
  MAIN
FORTH

def parse_samples(output, engine, repetition, workloads, filter_batches: 1)
  counts = Hash.new(0)
  rows = output.lines.map do |line|
    workload, elapsed, checksum, extra = line.split
    batches = workload == 'filter' ? filter_batches : 1
    unless workloads.key?(workload) && (CHECKSUMS.fetch(workload).to_i * batches).to_s == checksum &&
           elapsed&.match?(/\A[1-9]\d*\z/) && extra.nil?
      raise "invalid #{engine} sample #{line.inspect}"
    end

    counts[workload] += 1
    [engine, repetition, workload, counts[workload], elapsed, checksum, batches]
  end
  raise "incomplete #{engine} samples #{counts.inspect}" unless counts == workloads

  rows
end

def measure_rust(engine, repetition, binary, applications, filter, filter_batches)
  warn "Measuring #{engine}, repetition #{repetition}"
  workloads = CHECKSUMS.keys.to_h { |workload| [workload, 9] }
  output = if engine.start_with?('rust-jit')
             native_sample(binary, applications, %w[CRC-WORKLOAD FINGERPRINT-WORKLOAD INDEX-WORKLOAD]) +
               native_sample(binary, filter, %w[FILTER-BATCH])
           else
             [applications, filter].map { |path| run(binary, 'standard', '--memory', '4M', path) }.join
           end
  parse_samples(output, engine, repetition, workloads, filter_batches: filter_batches)
end

def measure_others(env, lisp, filter, directory, filter_batches)
  warn 'Measuring SBCL, Gforth, pForth and ccforth'
  csv = File.join(directory, 'applications.csv')
  run(env.merge('RAW_CSV' => csv, 'BASELINE' => nil), 'sh', File.join(lisp, 'run-real.sh'))
  groups = CSV.read(csv, headers: true).filter_map do |row|
    next if row['workload'] == 'compile'

    [row['engine'], "#{row['workload']} #{row['microseconds']} #{row['checksum']}\n"]
  end.group_by(&:first)
  engines = %w[sbcl gforth-fast pforth ccforth]
  raise "unexpected engines #{groups.keys.inspect}" unless groups.keys.sort == engines.sort

  applications = CHECKSUMS.keys.reject { |name| name == 'filter' }
  rows = engines.flat_map do |engine|
    workloads = applications.to_h { |name| [name, engine == 'sbcl' ? 7 : 9] }
    parse_samples(groups.fetch(engine).map(&:last).join, engine, 1, workloads)
  end
  gf_path = File.join(directory, 'filter-gforth.fs')
  pf_path = File.join(directory, 'filter-pforth.fs')
  cc_path = File.join(directory, 'filter-ccforth.fs')
  trial = FILTER_TRIAL % [filter_batches, '']
  File.write(gf_path, filter + IDENTITY + trial + FILTER_TIMING + "MAIN BYE\n")
  File.write(pf_path, filter + IDENTITY + trial + PFORTH_TIMING)
  File.write(cc_path, filter + OPAQUE_C + trial + FILTER_TIMING)
  c_binary = File.join(directory, 'filter-ccforth')
  compile_ccforth(env, cc_path, c_binary)
  filters = {
    'sbcl' => run(env.merge('FORTH_FILTER_BATCHES' => filter_batches.to_s),
                  env.fetch('SBCL'), '--noinform', '--no-userinit', '--no-sysinit',
                  '--script', File.join(__dir__, 'filter-sbcl.lisp')),
    'gforth-fast' => run(env.fetch('GFORTH'), gf_path),
    'pforth' => run('perl', File.join(lisp, 'real-pforth-clock.pl'), env.fetch('PFORTH'), pf_path),
    'ccforth' => run(c_binary)
  }
  rows + filters.flat_map do |engine, output|
    parse_samples(output, engine, 1, { 'filter' => 9 }, filter_batches: filter_batches)
  end
end

mode = ARGV.shift if %w[--jit --compare-jit].include?(ARGV.first)
abort "Usage: ruby #{$PROGRAM_NAME} [--jit | --compare-jit] BASELINE_FORTH OPTIMIZED_FORTH RESULTS_CSV" unless ARGV.length == 3
baseline, optimized, csv = ARGV.map { |path| File.expand_path(path) }
env = %w[LISP_FORTH GFORTH PFORTH CCFORTH].to_h { |key| [key, ENV.fetch(key)] }
env['SBCL'] = ENV.fetch('SBCL', 'sbcl')
env['CLANG'] = ENV.fetch('CLANG', 'clang')
lisp = File.join(env.fetch('LISP_FORTH'), 'benchmarks')
filter = File.read(File.join(__dir__, 'filter.fs'))
# A larger trial keeps sub-microsecond filter batches above UTIME's resolution.
filter_batches = Integer(ENV.fetch('FORTH_FILTER_BATCHES', '64'), 10)
abort 'FORTH_FILTER_BATCHES must be between 1 and 1024' unless (1..1024).cover?(filter_batches)

Dir.mktmpdir('forth-standard-bench.') do |directory|
  applications = File.join(directory, 'applications.fs')
  rust_filter = File.join(directory, 'filter-rust.fs')
  File.write(applications, File.read(File.join(lisp, 'real-kernels.fs')) +
             File.read(File.join(lisp, 'real-setup.fs')) + IDENTITY +
             File.read(File.join(lisp, 'real-utime.fs')) + "MAIN BYE\n")
  # Keep separate native FILTER-BATCH invocations under the per-region step cap.
  rust_trial = FILTER_TRIAL % [filter_batches, ' >R R>']
  File.write(rust_filter, filter + IDENTITY + rust_trial + FILTER_TIMING + "MAIN BYE\n")
  before, after = case mode
                  when '--compare-jit' then %w[rust-jit-before rust-jit]
                  when '--jit' then %w[rust-interp rust-jit]
                  else %w[rust-before rust]
                  end
  runs = [[before, 1, baseline], [after, 1, optimized],
          [after, 2, optimized], [before, 2, baseline]]
  rows = runs.flat_map { |run_spec| measure_rust(*run_spec, applications, rust_filter, filter_batches) }
  rows.concat(measure_others(env, lisp, filter, directory, filter_batches))

  CSV.open(csv, 'w') do |output|
    output << %w[engine repetition workload trial elapsed_us checksum batches]
    rows.each { |row| output << row }
  end
  puts 'engine,workload,trials,median_ms,mad_ms'
  rows.group_by { |engine, _, workload| [engine, workload] }.each do |key, samples|
    times = samples.map { |sample| sample.fetch(4).to_f / (1000 * sample.fetch(6)) }
    center = median(times)
    mad = median(times.map { |sample| (sample - center).abs })
    puts format('%s,%s,%d,%.6f,%.6f', *key, times.length, center, mad)
  end
end
