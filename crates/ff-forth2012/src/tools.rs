use std::ops::Range;

use forthling::{Cell, Extension, Forth, Res, Throw};

const CELL_BYTES: usize = size_of::<Cell>();
const INVALID_ADDRESS: Cell = -9;
const CONTROL_MISMATCH: Cell = -22;
const INVALID_ARGUMENT: Cell = -24;
const NOT_CREATED: Cell = -31;
const STACK_UNDERFLOW: Cell = -4;

#[derive(Clone, Copy)]
enum Op {
    End,
    Literal,
    Body,
    Fetch,
    Store,
    Dup,
    Drop,
    Swap,
    Add,
    Sub,
    Mul,
    Xor,
}

const WORDS: [(&str, Op); 12] = [
    ("END-CODE", Op::End),
    ("LIT", Op::Literal),
    ("BODY", Op::Body),
    ("FETCH", Op::Fetch),
    ("STORE", Op::Store),
    ("DUP", Op::Dup),
    ("DROP", Op::Drop),
    ("SWAP", Op::Swap),
    ("ADD", Op::Add),
    ("SUB", Op::Sub),
    ("MUL", Op::Mul),
    ("XOR", Op::Xor),
];

pub(crate) struct ProgrammingTools;

impl Extension for ProgrammingTools {
    fn name(&self) -> &'static str {
        "FF-PROGRAMMING-TOOLS"
    }

    fn install(&self, forth: &mut Forth) {
        let core = forth.wordlist("FORTH");
        let assembler = forth.wordlist("ASSEMBLER");
        let editor = forth.wordlist("EDITOR");
        for (byte, (name, _)) in WORDS.into_iter().enumerate() {
            forth
                .add_word(assembler, name, move |forth| {
                    forth.push(forthling::to_cell(byte));
                    Ok(())
                })
                .expect("assembler vocabulary");
        }
        forth
            .add_word(core, "(FF-LITERAL)", parse_literal)
            .expect("literal parser");
        forth
            .add_word(core, "(FF-RUN-CODE)", run_code)
            .expect("virtual machine");
        forth.push(assembler);
        forth.push(editor);
        forth
            .interpret(include_str!("tools.fs"))
            .expect("programming-tools definitions");
    }
}

fn parse_literal(forth: &mut Forth) -> Res {
    let bytes = forth.pop_bytes()?;
    let value = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|token| token.parse::<Cell>().ok())
        .ok_or_else(|| Throw::new(INVALID_ARGUMENT))?;
    forth.push(value);
    Ok(())
}

fn address(value: Cell) -> Res<usize> {
    usize::try_from(value).map_err(|_| Throw::new(INVALID_ADDRESS))
}

fn cell_range(start: usize) -> Res<Range<usize>> {
    let end = start
        .checked_add(CELL_BYTES)
        .ok_or_else(|| Throw::new(INVALID_ADDRESS))?;
    Ok(start..end)
}

fn fetch(forth: &Forth, start: usize) -> Res<Cell> {
    let bytes = forth
        .memory()
        .get(cell_range(start)?)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| Throw::new(INVALID_ADDRESS))?;
    Ok(Cell::from_le_bytes(bytes))
}

fn run_code(forth: &mut Forth) -> Res {
    let body = forth.pop()?;
    let mut pc = address(forth.pop()?)?;
    if pc == 0 {
        return Err(Throw::new(CONTROL_MISMATCH));
    }
    loop {
        let byte = *forth
            .memory()
            .get(pc)
            .ok_or_else(|| Throw::new(INVALID_ADDRESS))?;
        pc += 1;
        let operation = WORDS
            .get(usize::from(byte))
            .map(|&(_, op)| op)
            .ok_or_else(|| Throw::new(INVALID_ARGUMENT))?;
        match operation {
            Op::End => return Ok(()),
            Op::Literal => {
                let value = fetch(forth, pc)?;
                pc += CELL_BYTES;
                forth.push(value);
            }
            Op::Body if body < 0 => return Err(Throw::new(NOT_CREATED)),
            Op::Body => forth.push(body),
            Op::Fetch => {
                let start = address(forth.pop()?)?;
                forth.push(fetch(forth, start)?);
            }
            Op::Store => {
                let start = address(forth.pop()?)?;
                let value = forth.pop()?;
                forth
                    .memory_mut()
                    .get_mut(cell_range(start)?)
                    .ok_or_else(|| Throw::new(INVALID_ADDRESS))?
                    .copy_from_slice(&value.to_le_bytes());
            }
            Op::Dup => {
                let value = *forth
                    .stack()
                    .last()
                    .ok_or_else(|| Throw::new(STACK_UNDERFLOW))?;
                forth.push(value);
            }
            Op::Drop => {
                forth.pop()?;
            }
            Op::Swap => {
                let right = forth.pop()?;
                let left = forth.pop()?;
                forth.push(right);
                forth.push(left);
            }
            Op::Add | Op::Sub | Op::Mul | Op::Xor => {
                let right = forth.pop()?;
                let left = forth.pop()?;
                let value = match operation {
                    Op::Add => left.wrapping_add(right),
                    Op::Sub => left.wrapping_sub(right),
                    Op::Mul => left.wrapping_mul(right),
                    _ => left ^ right,
                };
                forth.push(value);
            }
        }
    }
}
