use std::io::{self, BufRead, Write};

use ff_core::{Code, Diagnostic, Error, Limits, Session, Type, WordInfo};

use crate::transport::{BoundedBuffer, Line, read_line};
use crate::{display_compile_error, display_report, display_runtime_error};

const MAX_WORDS: usize = 64;
const COMMAND_BYTES: usize = 1 << 20;
const MAX_REPARSE_MULTIPLIER: usize = 8;

#[derive(Default)]
struct Pending {
    source: String,
    reparse_bytes: usize,
    incomplete: Option<Diagnostic>,
}

pub(crate) fn run(
    input: &mut impl BufRead,
    output: &mut impl Write,
    diagnostics: &mut impl Write,
    limits: Limits,
    interactive: bool,
) -> io::Result<()> {
    let mut session = Session::new(limits);
    let mut pending = Pending::default();
    let mut bytes = Vec::new();
    loop {
        if interactive {
            let prompt = if pending.source.is_empty() {
                "forth> "
            } else {
                "....> "
            };
            write!(output, "{prompt}")?;
            output.flush()?;
        }
        match read_line(input, &mut bytes, limits.source_bytes)? {
            Line::Eof => {
                if let Some(error) = &pending.incomplete {
                    display_compile_error(diagnostics, &pending.source, error)?;
                }
                return Ok(());
            }
            Line::TooLong => {
                writeln!(
                    diagnostics,
                    "CompileLimit - input line exceeds the source byte limit"
                )?;
                pending = Pending::default();
                continue;
            }
            Line::Ready => {}
        }
        let Ok(line) = std::str::from_utf8(&bytes) else {
            writeln!(diagnostics, "LexError - source must be valid UTF-8")?;
            pending = Pending::default();
            continue;
        };
        if let Some(command) = line.trim_ascii().strip_prefix(',') {
            match command {
                "quit" => return Ok(()),
                "reset" => {
                    session = Session::new(limits);
                    pending = Pending::default();
                    writeln!(output, "Session reset.")?;
                }
                "limits" => {
                    serde_json::to_writer(&mut *output, &limits).map_err(io::Error::other)?;
                    writeln!(output)?;
                }
                "words" => show_words(&session, output, diagnostics)?,
                other => {
                    match other.split_once(|character: char| character.is_ascii_whitespace()) {
                        Some(("describe", name)) => {
                            if let Some(word) = session.describe_word(name.trim_ascii()) {
                                let mut shown = BoundedBuffer::new(COMMAND_BYTES);
                                match show_word(&mut shown, word) {
                                    Ok(()) => output.write_all(&shown.bytes)?,
                                    Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                                        writeln!(
                                            diagnostics,
                                            "The word description exceeds the output limit."
                                        )?;
                                    }
                                    Err(error) => return Err(error),
                                }
                            } else {
                                writeln!(diagnostics, "Word not found.")?;
                            }
                        }
                        _ => writeln!(
                            diagnostics,
                            "Commands are ,quit, ,reset, ,limits, ,words, and ,describe NAME."
                        )?,
                    }
                }
            }
            output.flush()?;
            continue;
        }
        if pending.source.is_empty() && line.trim_ascii().is_empty() {
            continue;
        }
        let next_size = pending.source.len().saturating_add(line.len());
        pending.reparse_bytes = pending.reparse_bytes.saturating_add(next_size);
        let reparse_limit = limits.source_bytes.saturating_mul(MAX_REPARSE_MULTIPLIER);
        if next_size > limits.source_bytes || pending.reparse_bytes > reparse_limit {
            writeln!(
                diagnostics,
                "CompileLimit - incomplete submission exceeds its buffering limit"
            )?;
            pending = Pending::default();
            continue;
        }
        pending.source.push_str(line);
        match session.eval(&pending.source) {
            Ok(report) => display_report(output, &report)?,
            Err(Error::Compile(error)) if error.code == Code::Incomplete => {
                pending.incomplete = Some(error);
                continue;
            }
            Err(Error::Compile(error)) => {
                display_compile_error(diagnostics, &pending.source, &error)?
            }
            Err(Error::Runtime(error)) => {
                if !error.output.is_empty() {
                    writeln!(output, "{}", error.output)?;
                    output.flush()?;
                }
                display_runtime_error(diagnostics, &pending.source, &error)?;
            }
        }
        pending = Pending::default();
        output.flush()?;
    }
}

fn show_words(
    session: &Session,
    output: &mut impl Write,
    diagnostics: &mut impl Write,
) -> io::Result<()> {
    let mut shown = BoundedBuffer::new(COMMAND_BYTES);
    let mut clipped = false;
    for (index, word) in session.list_words().enumerate() {
        if index == MAX_WORDS {
            clipped = true;
            break;
        }
        let before = shown.bytes.len();
        if let Err(error) = show_word(&mut shown, word) {
            if error.kind() != io::ErrorKind::FileTooLarge {
                return Err(error);
            }
            shown.bytes.truncate(before);
            clipped = true;
            break;
        }
    }
    output.write_all(&shown.bytes)?;
    if clipped {
        writeln!(diagnostics, "The word list exceeds the display limit.")?;
    }
    Ok(())
}

fn show_word(output: &mut impl Write, word: &WordInfo) -> io::Result<()> {
    write!(output, "{} @{} (", word.name.escape_debug(), word.version)?;
    for ty in &word.signature.inputs {
        write!(output, " {}", type_name(*ty))?;
    }
    write!(output, " --")?;
    for ty in &word.signature.outputs {
        write!(output, " {}", type_name(*ty))?;
    }
    write!(output, " )")?;
    if !word.dependencies.is_empty() {
        write!(output, " uses")?;
        for dependency in &word.dependencies {
            write!(output, " @{dependency}")?;
        }
    }
    writeln!(output)
}

fn type_name(ty: Type) -> &'static str {
    match ty {
        Type::I64 => "i64",
        Type::Bool => "bool",
        Type::BufI64 => "buf-i64",
    }
}
