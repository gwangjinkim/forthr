use forthr::standard::{Cell, Throw, session};

fn square(value: Cell) -> Cell {
    value.wrapping_mul(value)
}

fn main() -> Result<(), Throw> {
    let mut forth = session();
    let words = forth.wordlist("FORTH");
    forth.add_word(words, "RUST-SQUARE", |forth| {
        let value = forth.pop()?;
        forth.push(square(value));
        Ok(())
    })?;
    forth.interpret(": APPLY RUST-SQUARE 1+ ;")?;
    forth.push(7);
    forth.interpret("APPLY")?;
    let result = forth.pop()?;
    assert_eq!(result, 50);
    println!("{result}");
    Ok(())
}
