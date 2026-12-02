require 'open3'

IDENTITY = ": BENCH-OPAQUE ;\n"
OPAQUE_C = <<~FORTH.freeze
  CODE BENCH-OPAQUE n -- n
    __asm__ __volatile__("" : "+r"(p0) : : "memory");
    return p0;
  ;CODE
FORTH

def run(*args, **options)
  output, status = Open3.capture2(*args, **options, stdin_data: '')
  raise "#{args.find { |arg| arg.is_a?(String) }} failed with #{status}" unless status.success?

  output
end

def native_sample(binary, path, required, **options)
  output, report, status = Open3.capture3(
    binary, 'standard', '--jit', '--jit-stats', '--memory', '4M', path, **options, stdin_data: ''
  )
  match = report.match(/^standard jit compiled=(\d+) attempts=\d+ executions=(\d+) steps=(\d+) retries=(\d+) words=(\S*)$/)
  unless status.success? && match && match[1].to_i > 0 && match[2].to_i > 0 &&
         match[3].to_i > 0 && match[4] == '0' && (required - match[5].split(',')).empty?
    raise "native execution was not confirmed for #{path}: #{report}"
  end

  warn report.strip
  output
end

def compile_ccforth(env, source, binary)
  c_source = "#{binary}.c"
  File.write(c_source, run(env.fetch('CCFORTH'), '-c', source))
  run(env.fetch('CLANG'), '-std=c11', '-O3', '-march=native', '-flto', '-fwrapv',
      '-fno-strict-aliasing', c_source, '-lm', '-o', binary)
end

def median(values)
  sorted = values.sort
  (sorted[(sorted.length - 1) / 2] + sorted[sorted.length / 2]) / 2.0
end
