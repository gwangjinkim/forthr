#!/usr/bin/env ruby
require 'csv'
require 'digest'
require 'tmpdir'
require_relative '../support'

KERNEL = File.join(__dir__, 'kernels.fs')
SCHEMA = %w[barcode detected_genes total_umis mitochondrial_umis].freeze
ENGINE_ORDER = %w[rust-jit rust-interp sbcl gforth-fast pforth ccforth].freeze
WARMUPS = 4

def dataset(path)
  source = File.binread(path)
  table = CSV.parse(source, headers: true, col_sep: "\t")
  abort 'Invalid PBMC metrics header or empty dataset' unless table.headers == SCHEMA && !table.empty?

  records = []
  barcodes = []
  masks = []
  base_length = nil
  table.each_with_index do |row, index|
    barcode, *values = row.fields
    genes, total, mito = row_values = values.map { |value| Integer(value, 10) }
    parts = barcode&.match(/\A([ACGT]{1,16})-([1-9][0-9]*)\z/)
    unless parts && (1..total).cover?(genes) &&
           (0..total).cover?(mito) && total <= (2**63 - 1) / 100
      abort "Invalid cell on data row #{index + 1}"
    end

    bases, group = parts.captures
    base_length ||= bases.length
    abort "Inconsistent barcode length on data row #{index + 1}" unless bases.length == base_length
    barcodes << [bases.tr('ACGT', '0123').to_i(4), Integer(group, 10)]
    records.concat(row_values)
    passes = genes > 200 && genes < 2500
    masks << (passes && 100 * mito < 5 * total ? 1 : 0) + (passes && 100 * mito < 10 * total ? 2 : 0)
  end
  groups = barcodes.map(&:last).uniq.sort.each_with_index.to_h
  abort 'Barcode keys exceed the fixed-width 32-bit query permutation' if 4**base_length * groups.size > 2**32

  # Include the GEM group so repeated base sequences in different groups
  # remain distinct. Single-group datasets keep their original encoding.
  keys = barcodes.map { |sequence, group| sequence * groups.size + groups.fetch(group) }
  abort 'Duplicate PBMC barcode' unless keys.uniq.size == keys.size

  sorted_keys = keys.sort
  ranks = sorted_keys.each_with_index.to_h
  # Multiplication by an odd number permutes 32-bit keys without a random seed.
  queries = keys.sort_by { |key| (key * 2_654_435_761) & 0xffff_ffff }
  qc = masks.each_with_index.sum { |mask, index| mask * (index + 1) }
  lookup = queries.each_with_index.sum { |key, index| (ranks.fetch(key) + 1) * (index + 1) }

  # The warm-up checks that both kernels respond to an in-memory input change.
  qc_row = masks.index { |mask| mask != 0 }
  replacement = queries.first == sorted_keys.first ? sorted_keys.last : sorted_keys.first
  abort 'Need a retained cell and at least two barcodes' unless qc_row && keys.size >= 2

  warn "metrics_sha256=#{Digest::SHA256.hexdigest(source)} barcodes=#{keys.size} groups=#{groups.size} " \
       "baseline_kept=#{masks.count(3)} candidate_kept=#{masks.count(3) + masks.count(2)} changed=#{masks.count(2)}"
  [{ 'qc' => qc, 'barcode' => lookup }, (records + sorted_keys + queries).pack('Q<*'), keys.size,
   [qc_row, qc - (qc_row + 1) * masks[qc_row], replacement, lookup - ranks.fetch(queries.first) + ranks.fetch(replacement)]]
end

def timed_trial(name, trials, p_forth)
  if p_forth
    <<~FORTH
        #{trials} 0 ?DO
          ." START #{name} " I . CR FLUSHEMIT
          #{name}-trial
          ." END #{name} " I . U. CR FLUSHEMIT
        LOOP
    FORTH
  else
    <<~FORTH
        #{trials} 0 ?DO
          UTIME 2>R #{name}-trial UTIME 2R> D-
          ." #{name} " D. U. CR
        LOOP
    FORTH
  end
end

def driver(count, passes, trials, checksums, mutations, p_forth:, rust:)
  qc_row, qc_changed, new_key, lookup_changed = mutations
  boundary = rust ? ' >R R>' : ''
  timer = checksums.keys.map do |name|
    "#{WARMUPS} 0 ?DO #{name}-trial DROP LOOP\n" + timed_trial(name, trials, p_forth)
  end.join
  <<~FORTH
    #{count} CONSTANT CELL-COUNT
    VARIABLE PB-DATA
    : load-data
      CELL-COUNT 5 * CELLS DUP ALLOCATE THROW PB-DATA !
      S" cells.bin" R/O BIN OPEN-FILE THROW >R
      PB-DATA @ OVER R@ READ-FILE THROW
      <> IF R> CLOSE-FILE DROP -1 THROW THEN
      R> CLOSE-FILE THROW ;
    : qc-once PB-DATA @ BENCH-OPAQUE CELL-COUNT qc-scan BENCH-OPAQUE ;
    : barcode-once
      PB-DATA @ BENCH-OPAQUE DUP CELL-COUNT 4 * CELLS + SWAP CELL-COUNT 3 * CELLS +
      CELL-COUNT barcode-lookups BENCH-OPAQUE ;
    : qc-trial 0 #{passes} 0 ?DO qc-once#{boundary} + LOOP ;
    : barcode-trial 0 #{passes} 0 ?DO barcode-once#{boundary} + LOOP ;
    : verify-data
      PB-DATA @ #{qc_row * 3} CELLS + DUP @ >R
      0 OVER ! qc-once #{qc_changed} <> IF -1 THROW THEN R> SWAP !
      PB-DATA @ CELL-COUNT 4 * CELLS + DUP @ >R
      #{new_key} OVER ! barcode-once #{lookup_changed} <> IF -1 THROW THEN R> SWAP !
      qc-once #{checksums.fetch('qc')} <> IF -1 THROW THEN
      barcode-once #{checksums.fetch('barcode')} <> IF -1 THROW THEN ;
    : MAIN
      load-data verify-data
      #{timer}
      PB-DATA @ FREE THROW ;
  FORTH
end

def samples(output, engine, round, checksums, passes, trials)
  observed = Hash.new(0)
  rows = output.lines.map do |line|
    name, elapsed, checksum, extra = line.split
    unless checksums.key?(name) && (checksums.fetch(name) * passes).to_s == checksum &&
           elapsed&.match?(/\A[1-9]\d*\z/) && extra.nil?
      raise "Invalid #{engine} sample #{line.inspect}"
    end
    observed[name] += 1
    [engine, round, name, observed[name], elapsed, checksum, passes]
  end
  raise "Incomplete #{engine} samples #{observed.inspect}" unless observed == checksums.transform_values { trials }

  rows
end

def settings
  env = %w[LISP_FORTH GFORTH PFORTH CCFORTH].to_h { |key| [key, File.expand_path(ENV.fetch(key))] }
  env.merge('SBCL' => ENV.fetch('SBCL', 'sbcl'), 'CLANG' => ENV.fetch('CLANG', 'clang'))
end

abort "Usage: ruby #{$PROGRAM_NAME} METRICS.tsv FORTH_BIN RESULTS.csv [PASSES [TRIALS]]" unless (3..5).cover?(ARGV.size)
metrics, rust, results = ARGV.take(3).map { |path| File.expand_path(path) }
passes = Integer(ARGV[3] || '64', 10)
trials = Integer(ARGV[4] || '9', 10)
abort 'PASSES and TRIALS must be positive' unless passes.positive? && trials.positive?
env = settings
baseline = ENV['RUST_JIT_BASELINE']
baseline = File.expand_path(baseline) if baseline
native_batch = ENV['RUST_NATIVE_BATCH'] == '1'
checksums, binary, count, mutations = dataset(metrics)

Dir.mktmpdir('forth-pbmc3k.') do |dir|
  input = File.join(dir, 'cells.bin')
  File.binwrite(input, binary)
  files = %w[rust gforth pforth ccforth].to_h do |kind|
    file = File.join(dir, "#{kind}.fs")
    source = kind == 'ccforth' ? OPAQUE_C : IDENTITY
    source += File.read(KERNEL) + driver(count, passes, trials, checksums, mutations,
                                          p_forth: kind == 'pforth', rust: kind == 'rust' && !native_batch)
    source += "MAIN\n" if kind == 'pforth'
    source += "MAIN BYE\n" if %w[rust gforth].include?(kind)
    File.write(file, source)
    [kind, file]
  end
  c_binary = File.join(dir, 'cc-pbmc3k')
  compile_ccforth(env, files.fetch('ccforth'), c_binary)
  clock = File.join(env.fetch('LISP_FORTH'), 'benchmarks', 'real-pforth-clock.pl')
  required = %w[QC-ONCE BARCODE-ONCE]
  required.concat(%w[QC-TRIAL BARCODE-TRIAL]) if native_batch
  run_jit = ->(binary) { native_sample(binary, files.fetch('rust'), required, chdir: dir) }
  engines = {
    'rust-jit' => -> { run_jit.call(rust) },
    'rust-interp' => -> { run(rust, 'standard', '--memory', '4M', files.fetch('rust'), chdir: dir) },
    'sbcl' => -> {
      run({ 'LISP_FORTH' => env.fetch('LISP_FORTH') }, env.fetch('SBCL'), '--noinform', '--no-userinit',
          '--no-sysinit', '--script', File.join(__dir__, 'sbcl.lisp'), KERNEL, input,
          passes.to_s, trials.to_s, WARMUPS.to_s)
    },
    'gforth-fast' => -> { run(env.fetch('GFORTH'), files.fetch('gforth'), chdir: dir) },
    'pforth' => -> { run('perl', clock, env.fetch('PFORTH'), files.fetch('pforth'), chdir: dir) },
    'ccforth' => -> { run(c_binary, chdir: dir) }
  }
  order = ENGINE_ORDER
  if baseline
    engines['rust-jit-before'] = -> { run_jit.call(baseline) }
    order = ['rust-jit-before'] + order
  end
  rows = [order, order.reverse].each_with_index.flat_map do |sequence, index|
    sequence.flat_map do |engine|
      warn "Measuring #{engine}, repetition #{index + 1}"
      samples(engines.fetch(engine).call, engine, index + 1, checksums, passes, trials)
    end
  end
  CSV.open(results, 'w') do |csv|
    csv << %w[engine repetition workload trial elapsed_us checksum passes]
    rows.each { |row| csv << row }
  end
  puts 'engine,workload,trials,median_us_per_pass,mad_us_per_pass,checksum_per_pass'
  rows.group_by { |engine, _, workload| [engine, workload] }.each do |key, group|
    times = group.map { |sample| sample.fetch(4).to_f / passes }
    center = median(times)
    mad = median(times.map { |time| (time - center).abs })
    puts format('%s,%s,%d,%.4f,%.4f,%d', *key, group.size, center, mad, checksums.fetch(key.last))
  end
end
