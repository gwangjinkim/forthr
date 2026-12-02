use std::io::{self, BufRead, Write};

use serde::Serialize;

pub(crate) enum Line {
    Ready,
    TooLong,
    Eof,
}

pub(crate) fn read_line(
    input: &mut impl BufRead,
    buffer: &mut Vec<u8>,
    limit: usize,
) -> io::Result<Line> {
    buffer.clear();
    let mut too_long = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok(if too_long {
                Line::TooLong
            } else if buffer.is_empty() {
                Line::Eof
            } else {
                Line::Ready
            });
        }

        let newline = chunk.iter().position(|&byte| byte == b'\n');
        let count = newline.map_or(chunk.len(), |position| position + 1);
        if count > limit - buffer.len() {
            too_long = true;
        }
        if !too_long {
            buffer.extend_from_slice(&chunk[..count]);
        }
        input.consume(count);
        if newline.is_some() {
            return Ok(if too_long { Line::TooLong } else { Line::Ready });
        }
    }
}

pub(crate) struct BoundedBuffer {
    pub(crate) bytes: Vec<u8>,
    limit: usize,
}

impl BoundedBuffer {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
        }
    }
}

impl Write for BoundedBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::Error::from(io::ErrorKind::FileTooLarge));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn bounded_json(value: &impl Serialize, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let mut buffer = BoundedBuffer::new(limit);
    match serde_json::to_writer(&mut buffer, value) {
        Ok(()) => Ok(Some(buffer.bytes)),
        Err(error) if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) => Ok(None),
        Err(error) => Err(io::Error::other(error)),
    }
}
