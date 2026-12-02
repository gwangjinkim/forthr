use crate::{Code, Diagnostic, Limits, Span};

pub(crate) struct Token<'a> {
    pub text: &'a str,
    pub span: Span,
}

pub(crate) fn lex<'a>(source: &'a str, limits: &Limits) -> (Vec<Token<'a>>, Option<Diagnostic>) {
    let mut tokens = Vec::new();
    let error = scan(source, limits, &mut tokens).err();
    (tokens, error)
}

fn scan<'a>(
    source: &'a str,
    limits: &Limits,
    tokens: &mut Vec<Token<'a>>,
) -> Result<(), Diagnostic> {
    if source.len() > limits.source_bytes {
        return Err(Diagnostic::new(
            Code::CompileLimit,
            Span::new(0, source.len()),
            "source byte limit exceeded",
        ));
    }

    let bytes = source.as_bytes();
    let mut cursor = 0;
    while let Some(&byte) = bytes.get(cursor) {
        let start = cursor;
        cursor += 1;
        match byte {
            byte if byte.is_ascii_whitespace() => {}
            b'\\' => {
                let tail = &source[cursor..];
                cursor += tail.find('\n').unwrap_or(tail.len());
            }
            b'(' => {
                push(tokens, limits.tokens, source, start, cursor)?;
                let tail = &source[cursor..];
                let end = cursor + tail.find(')').unwrap_or(tail.len());
                push(tokens, limits.tokens, source, cursor, end)?;
                if end == source.len() {
                    return Err(Diagnostic::new(
                        Code::Incomplete,
                        Span::new(start, end),
                        "unclosed parenthesized comment or signature",
                    ));
                }
                cursor = end + 1;
                push(tokens, limits.tokens, source, end, cursor)?;
            }
            b':' | b';' | b')' => push(tokens, limits.tokens, source, start, cursor)?,
            _ => {
                // A boundary is either an ASCII delimiter or the end of the UTF-8 source.
                while bytes.get(cursor).is_some_and(|&byte| !is_separator(byte)) {
                    cursor += 1;
                }
                if !bytes[start..cursor].is_ascii() {
                    return Err(Diagnostic::new(
                        Code::LexError,
                        Span::new(start, cursor),
                        "ordinary tokens must be ASCII",
                    ));
                }
                push(tokens, limits.tokens, source, start, cursor)?;
            }
        }
    }
    Ok(())
}

fn is_separator(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b':' | b';' | b'(' | b')' | b'\\')
}

fn push<'a>(
    tokens: &mut Vec<Token<'a>>,
    limit: usize,
    source: &'a str,
    start: usize,
    end: usize,
) -> Result<(), Diagnostic> {
    let span = Span::new(start, end);
    if tokens.len() == limit {
        return Err(Diagnostic::new(
            Code::CompileLimit,
            span,
            "token limit exceeded",
        ));
    }
    tokens.push(Token {
        text: &source[start..end],
        span,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn texts<'a>(tokens: &[Token<'a>]) -> Vec<&'a str> {
        tokens.iter().map(|token| token.text).collect()
    }

    #[test]
    fn structural_delimiters_and_line_comments_need_no_preceding_space() {
        let source = ":square(i64 -- i64)dup *;2 -3 +\\ ignored 日本語\n-";
        let (tokens, error) = lex(source, &Limits::default());
        assert!(error.is_none());
        assert_eq!(
            texts(&tokens),
            [
                ":",
                "square",
                "(",
                "i64 -- i64",
                ")",
                "dup",
                "*",
                ";",
                "2",
                "-3",
                "+",
                "-"
            ]
        );
        assert_eq!(tokens[1].span, Span::new(1, 7));
        assert_eq!(tokens[11].span, Span::new(source.len() - 1, source.len()));
    }

    #[test]
    fn parenthesized_text_keeps_unicode_and_does_not_nest() {
        let source = "(α ( \\ ; :)2()";
        let (tokens, error) = lex(source, &Limits::default());
        assert!(error.is_none());
        assert_eq!(texts(&tokens), ["(", "α ( \\ ; :", ")", "2", "(", "", ")"]);
        assert_eq!(tokens[1].span, Span::new(1, source.find(')').unwrap()));
    }

    #[test]
    fn invalid_ordinary_token_leaves_earlier_tokens_available() {
        let (tokens, error) = lex("1 xé 2", &Limits::default());
        assert_eq!(texts(&tokens), ["1"]);
        let error = error.unwrap();
        assert_eq!(error.code, Code::LexError);
        assert_eq!(error.span, Span::new(2, 5));
    }

    #[test]
    fn open_parenthesis_reports_incomplete_at_end_of_input() {
        let source = "1 (α";
        let (tokens, error) = lex(source, &Limits::default());
        assert_eq!(texts(&tokens), ["1", "(", "α"]);
        let error = error.unwrap();
        assert_eq!(error.code, Code::Incomplete);
        assert_eq!(error.span, Span::new(2, source.len()));
    }

    #[test]
    fn source_and_token_limits_are_inclusive() {
        let limits = Limits {
            source_bytes: 3,
            tokens: 2,
            ..Limits::default()
        };
        let (tokens, error) = lex("1 2", &limits);
        assert_eq!(texts(&tokens), ["1", "2"]);
        assert!(error.is_none());

        let (tokens, error) = lex("1 23", &limits);
        assert!(tokens.is_empty());
        assert_eq!(error.unwrap().code, Code::CompileLimit);

        let (tokens, error) = lex("1;;", &limits);
        assert_eq!(texts(&tokens), ["1", ";"]);
        let error = error.unwrap();
        assert_eq!(error.code, Code::CompileLimit);
        assert_eq!(error.span, Span::new(2, 3));
    }
}
