use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;

use ff_forth2012::{Forth, QUIT, Throw};

use crate::{CLI_ERROR, RUNTIME_ERROR};

const USAGE: &str = "Usage\n  forth standard [--jit [--jit-stats]] [--memory SIZE] [--blocks FILE] [--] [FILE ...]\n\nRuns conventional Forth files in one session. With no files, it reads standard input.\nThe JIT requires the jit feature and is for trusted programs.\nMemory defaults to 1M. The block file defaults to blocks.fb in the current directory.";

#[derive(Default)]
struct Options {
    jit: bool,
    jit_stats: bool,
    memory: Option<usize>,
    blocks: Option<PathBuf>,
    files: Vec<String>,
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Option<Options>, &'static str> {
    let mut options = Options::default();
    let mut parse_flags = true;
    while let Some(arg) = args.next() {
        let arg = arg
            .into_string()
            .map_err(|_| "source paths must be UTF-8")?;
        if parse_flags {
            match arg.as_str() {
                "--help" | "-h" => return Ok(None),
                "--" => {
                    parse_flags = false;
                    continue;
                }
                "--jit" => {
                    options.jit = true;
                    continue;
                }
                "--jit-stats" => {
                    options.jit_stats = true;
                    continue;
                }
                "--blocks" => {
                    let path = args.next().ok_or("--blocks requires a path")?;
                    if options.blocks.replace(path.into()).is_some() {
                        return Err("expected at most one --blocks path");
                    }
                    continue;
                }
                "--memory" => {
                    let value = args
                        .next()
                        .and_then(|value| value.into_string().ok())
                        .ok_or("--memory requires a size such as 4M")?;
                    let bytes = ff_forth2012::parse_memory_size(&value)
                        .map_err(|_| "--memory requires 64K to 4G in whole cells")?;
                    if options.memory.replace(bytes).is_some() {
                        return Err("expected at most one --memory size");
                    }
                    continue;
                }
                _ if arg.starts_with('-') => return Err("unknown standard option"),
                _ => {}
            }
        }
        options.files.push(arg);
    }
    if options.jit_stats && !options.jit {
        return Err("--jit-stats requires --jit");
    }
    Ok(Some(options))
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    let options = match parse(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}\n\n{USAGE}");
            return ExitCode::from(CLI_ERROR);
        }
    };
    // Nested CATCH uses the Rust stack in the conventional engine.
    let result = thread::Builder::new()
        .name("forth-standard".into())
        .stack_size(64 << 20)
        .spawn(move || run_session(options));
    match result {
        Ok(thread) => thread
            .join()
            .unwrap_or_else(|_| ExitCode::from(RUNTIME_ERROR)),
        Err(error) => {
            eprintln!("could not start the standard Forth interpreter: {error}");
            ExitCode::from(CLI_ERROR)
        }
    }
}

fn run_session(options: Options) -> ExitCode {
    let mut forth = options
        .memory
        .map_or_else(ff_forth2012::session, ff_forth2012::session_with_memory);
    if options.jit
        && let Err(error) = ff_forth2012::enable_jit(&mut forth)
    {
        eprintln!("{error}");
        return ExitCode::from(CLI_ERROR);
    }
    if let Some(path) = options.blocks
        && let Err(error) = forth.set_block_file(path)
    {
        return failure(&error);
    }
    forth.set_interactive(true);
    let result = run_input(&mut forth, options.files);
    if options.jit_stats
        && let Some(stats) = forth.native_stats()
    {
        eprintln!(
            "standard jit compiled={} attempts={} executions={} steps={} retries={} words={}",
            stats.compiled,
            stats.attempts,
            stats.executions,
            stats.native_steps,
            stats.retries,
            forth.native_words().join(","),
        );
    }
    result
}

fn run_input(forth: &mut Forth, files: Vec<String>) -> ExitCode {
    if files.is_empty() {
        return run_terminal(forth);
    }
    for path in files {
        let result = forth.include(&path);
        forth.flush();
        match result {
            Ok(()) if forth.finished() => break,
            Ok(()) => {}
            Err(error) if error.code == QUIT => return run_terminal(forth),
            Err(error) => return failure(&error),
        }
    }
    check_end(forth)
}

fn run_terminal(forth: &mut Forth) -> ExitCode {
    let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    while let Some(line) = forth.read_line() {
        let result = forth.interpret(&String::from_utf8_lossy(&line));
        forth.flush();
        match result {
            Ok(()) if forth.finished() => break,
            Ok(()) if terminal && forth.in_definition() => println!(" compiled"),
            Ok(()) if terminal => println!(" ok"),
            Ok(()) => {}
            Err(error) if error.code == QUIT => {}
            Err(error) if terminal => eprintln!("{error}"),
            Err(error) => return failure(&error),
        }
    }
    check_end(forth)
}

fn check_end(forth: &Forth) -> ExitCode {
    if forth.in_definition() && !forth.finished() {
        eprintln!("input ended inside a definition");
        ExitCode::from(RUNTIME_ERROR)
    } else {
        ExitCode::SUCCESS
    }
}

fn failure(error: &Throw) -> ExitCode {
    eprintln!("{error}");
    ExitCode::from(RUNTIME_ERROR)
}
