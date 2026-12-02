#!/usr/bin/env ruby
require "digest"
require "fileutils"
require "open3"
require "tmpdir"

PIN = "9773f84dd12390f342d37195da8848b04e1f4a23"
ARCHIVE_SHA256 = "fd4e48fecedb4d098176e0951be5198bfc7178cec3cddfbc06fcce452ad5a659"
EDITION_SHA256 = "d824d5a0919c555bab7996898bfa15c3d40f6da51f7621f18354a993f102fe05"
MAIN_GROUPS = [
  "Core", "Core extension", "Block", "Double number", "Exception",
  "Facility", "File-access", "Locals", "Memory-allocation",
  "Programming-tools", "Search-order", "String", "Total"
].freeze
FLOAT_GROUPS = %w[
  fatan2-test.fs ieee-arith-test.fs ieee-fprox-test.fs fpzero-test.4th
  fpio-test.4th to-float-test.4th paranoia.fth ak-fp-test.fth
].freeze
CASE_ERROR = /INCORRECT(?: FP| CELL)? RESULT:|WRONG NUMBER OF(?: FP)? RESULTS:/i
SKIP = /=== NOT TESTED ===|some search-order words not present/i

def line?(output, expected)
  output.lines.any? { |line| line.strip == expected }
end

def core_errors(output)
  problems = []
  [
    'RECEIVED: "forth-2012 probe"', "End of Core word set tests",
    "End of additional Core tests", "FF-CORE-COMPLETE 0"
  ].each { |marker| problems << "missing #{marker}" unless line?(output, marker) }
  problems
end

def main_errors(output)
  problems = []
  ["Forth tests completed", "FF-MAIN-COMPLETE 0"].each do |marker|
    problems << "missing #{marker}" unless line?(output, marker)
  end
  report = output.split(/^[[:blank:]]*Error Report[[:blank:]]*$/, 2)[1]
  rows = report.to_s.split(/^Forth tests completed\b/, 2)[0].to_s.lines.filter_map do |line|
    line.strip.match(/\A(.+?)\s+(-?\d+|n\/?a)\z/i)&.captures
  end
  problems << "unexpected test group list #{rows.map(&:first).inspect}" unless rows.map(&:first) == MAIN_GROUPS
  rows.each { |name, count| problems << "#{name}: #{count}" unless count == "0" }
  problems
end

def float_errors(output)
  problems = []
  FLOAT_GROUPS.each do |group|
    marker = "End of #{group}"
    problems << "missing #{marker}" unless line?(output, marker)
  end
  [
    "FP tests finished", "FF-FLOAT-COMPLETE",
    "No failures, defects nor flaws have been discovered."
  ].each { |marker| problems << "missing #{marker}" unless line?(output, marker) }
  counts = output.scan(/^#ERRORS:\s*(-?\d+)\s*$/).flatten
  problems << "unexpected floating counters #{counts.inspect}" unless counts == ["0"] * 5
  paranoia = output.scan(/^(?:FAILUREs\s+encountered|(?:SERIOUS )?DEFECTs\s+discovered|FLAWs\s+discovered)\s*=\s*(-?\d+)\s*$/).flatten
  problems << "unexpected Paranoia counters #{paranoia.inspect}" unless paranoia == ["0"] * 4
  problems
end

def xchar_errors(output)
  problems = []
  ["FF-XCHAR-BYTES £中", "FF-XCHAR-COMPLETE 0"].each do |marker|
    problems << "missing #{marker}" unless line?(output, marker)
  end
  problems
end

def watched_run(command, workdir, input, stdout, stderr)
  pid = Process.spawn(*command, chdir: workdir, in: input, out: stdout, err: stderr)
  deadline = Process.clock_gettime(Process::CLOCK_MONOTONIC) + 15
  done = nil
  loop do
    done = Process.waitpid2(pid, Process::WNOHANG)
    return done[1].exitstatus || 1 if done
    break if Process.clock_gettime(Process::CLOCK_MONOTONIC) >= deadline
    sleep 0.02
  end
  raise "exceeded 15 seconds"
ensure
  if pid && !done
    begin
      Process.kill("KILL", pid)
    rescue Errno::ESRCH
      # The child can exit between the nonblocking wait and the signal.
    end
    Process.waitpid(pid)
  end
end

def run_phase(label, engine, engine_options, source, dir, logdir, files, marker, input, verify)
  work = File.join(dir, label)
  FileUtils.cp_r(source, work)
  cwd = label == "float" ? File.join(work, "fp") : work
  File.write(File.join(cwd, "ff-marker.fth"), marker) if marker
  FileUtils.cp(File.join(__dir__, "xchar.fth"), cwd) if label == "xchar"
  input_path = File.join(work, "ff-input.txt")
  File.write(input_path, input)
  stdout = File.join(logdir, "#{label}.stdout")
  stderr = File.join(logdir, "#{label}.stderr")
  blockfile = File.join(work, "ff-test-blocks.fb")
  command = [engine, "standard", *engine_options, "--blocks", blockfile, *files]
  status = watched_run(command, cwd, input_path, stdout, stderr)
  output = File.read(stdout, encoding: "UTF-8")
  problems = []
  problems << "process exited #{status}" unless status.zero?
  problems << "test-case diagnostic" if CASE_ERROR.match?(output)
  problems << "tests were skipped" if SKIP.match?(output)
  problems.concat(verify.call(output))
  if problems.empty?
    puts "#{label}: PASS"
    true
  else
    puts "#{label}: FAIL (#{problems.join('; ')})"
    false
  end
rescue StandardError => err
  puts "#{label}: FAIL (#{err.message})"
  false
end

def inventory(pdf)
  abort "expected the published 2014 Forth 2012 PDF" unless Digest::SHA256.file(pdf).hexdigest == EDITION_SHA256
  text, status = Open3.capture2("pdftotext", "-f", "249", "-l", "258", "-layout", pdf, "-")
  abort "pdftotext could not read Annex E" unless status.success?
  entries = text.scan(/^[ \t]*[0-9]+(?:\.[0-9]+){2,}[ \t]+(\S+)/).flatten
  names = entries.map { |name| name.tr("’“”", "'\"\"") }.uniq.sort
  abort "unexpected Annex E inventory" unless entries.size == 450 && names.size == 435
  names
end

def inventory_errors(output, names)
  lines = output.lines.map(&:strip)
  expected = names.map { |name| "#{name} -1" }
  return [] if lines == expected

  ["missing or incorrect names #{(expected - lines).map { |line| line.delete_suffix(' -1') }.inspect}",
   "expected #{names.size} results, observed #{lines.size}"]
end

def run
  engine_options = ARGV.first == "--jit" ? [ARGV.shift] : []
  if ARGV.length != 4
    abort "usage: ruby #{File.basename(__FILE__)} [--jit] SUITE_ARCHIVE STANDARD_PDF FORTH_BINARY NEW_LOG_DIR"
  end
  archive, pdf, binary, logdir = ARGV.map { |file| File.expand_path(file) }
  abort "suite archive must match Forth-Standard v0.15.0 commit #{PIN}" unless Digest::SHA256.file(archive).hexdigest == ARCHIVE_SHA256
  abort "Forth CLI is not executable: #{binary}" unless File.executable?(binary)
  names = inventory(pdf)
  probe_words = ": ff-present? BL WORD DUP COUNT TYPE SPACE FIND NIP 0<> . CR ;\n" +
    names.map { |name| "ff-present? #{name}\n" }.join
  Dir.mkdir(logdir)
  Dir.mktmpdir("ff-forth2012.") do |dir|
    system("tar", "-xzf", archive, "-C", dir, exception: true)
    source = File.join(dir, "forth-standard-test-suite-#{PIN}", "src")
    probe = "forth-2012 probe\n"
    phases = [
      ["inventory", %w[ff-marker.fth], probe_words, "", ->(output) { inventory_errors(output, names) }],
      ["core", %w[tester.fr core.fr coreplustest.fth ff-marker.fth],
       "DECIMAL CR .( FF-CORE-COMPLETE ) #ERRORS @ . CR\n", probe, method(:core_errors)],
      ["main", %w[runtests.fth ff-marker.fth],
       "DECIMAL CR .( FF-MAIN-COMPLETE ) TOTAL-ERRORS @ . CR\n", probe, method(:main_errors)],
      ["float", %w[runfptests.fth ff-marker.fth],
       "CR .( FF-FLOAT-COMPLETE) CR\n", "", method(:float_errors)],
      ["xchar", %w[tester.fr xchar.fth], nil, "é€😀\n", method(:xchar_errors)]
    ]
    outcomes = phases.map do |label, files, marker, input, verify|
      run_phase(label, binary, engine_options, source, dir, logdir, files, marker, input, verify)
    end
    puts "logs: #{logdir}"
    exit(outcomes.all? ? 0 : 1)
  end
end

run if $PROGRAM_NAME == __FILE__
