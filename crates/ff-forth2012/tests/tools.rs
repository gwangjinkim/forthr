use ff_forth2012::{Forth, MemoryFs, session};

fn source_file(source: &str) -> Forth {
    let mut forth = session();
    let files = MemoryFs::with_limit(1 << 20);
    files
        .insert("program.fs", source.as_bytes().to_vec())
        .unwrap();
    forth.set_file_system(Box::new(files)).unwrap();
    forth.include("program.fs").unwrap();
    forth
}

#[test]
fn code_assembles_only_on_definition_and_reuses_the_code() {
    let mut forth =
        source_file("CODE bump\n  LIT 2 ADD\nEND-CODE\n: wrapper bump ; 40 wrapper 3 bump");
    assert_eq!(forth.stack(), [42, 5]);
    assert_eq!(
        forth.interpret("CODE bad JUMP END-CODE").unwrap_err().code,
        -13
    );
    forth.interpret("CODE fresh LIT 9 END-CODE").unwrap();
    assert_eq!(forth.interpret("bad").unwrap_err().code, -22);
    assert_eq!(forth.interpret("CODE short LIT").unwrap_err().code, -16);
}

#[test]
fn semicolon_code_attaches_one_program_to_separate_created_bodies() {
    let forth = source_file(
        ": body-maker CREATE , ;CODE\n  BODY FETCH LIT 2 ADD END-CODE\n\
         40 body-maker a 5 body-maker b : caller a ; caller b a",
    );
    assert_eq!(forth.stack(), [42, 7, 42]);
}

#[test]
fn assembler_and_editor_replace_the_first_word_list() {
    let mut forth = session();
    forth
        .set_file_system(Box::new(MemoryFs::with_limit(1 << 20)))
        .unwrap();
    forth
        .interpret(
            "GET-ORDER NIP ALSO ASSEMBLER GET-ORDER NIP NIP PREVIOUS\n\
                    ALSO EDITOR 1 WIPE-BLOCK S\" hello\" 1 0 LINE!\n\
                    1 0 LINE@ DROP 5 TYPE PREVIOUS",
        )
        .unwrap();
    assert_eq!(forth.stack(), [1, 2]);
    assert_eq!(forth.output(), b"hello");
}
