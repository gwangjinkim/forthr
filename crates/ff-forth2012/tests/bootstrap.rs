use forthling::{Forth, MIN_MEMORY};

fn cells(value: i128) -> [i64; 2] {
    [value as i64, (value >> 64) as i64]
}

fn execute(forth: &mut Forth, operands: &[i64], name: &str) -> Vec<i64> {
    for &value in operands {
        forth.push(value);
    }
    forth.interpret(name).unwrap();
    let result = forth.stack().to_vec();
    for _ in 0..result.len() {
        forth.pop().unwrap();
    }
    result
}

#[test]
fn source_arithmetic_matches_independent_wide_integer_oracles() {
    let mut forth = Forth::new();
    let mut seed = 0x243f6a8885a308d313198a2e03707344_u128;
    let edges = [
        0,
        -1,
        1,
        i128::MIN,
        i128::MAX,
        i128::from(u64::MAX),
        1_i128 << 64,
    ];
    let mut values = edges.to_vec();
    for _ in 0..50 {
        seed = seed
            .wrapping_mul(0xda942042e4dd58b5)
            .wrapping_add(0x9e3779b97f4a7c15);
        values.push(seed as i128);
    }
    for (i, &left) in values.iter().enumerate() {
        let right = values[(i * 53 + 3) % values.len()];
        let [lo1, hi1] = cells(left);
        let [lo2, hi2] = cells(right);
        let binary = [lo1, hi1, lo2, hi2];
        let unary = [lo1, hi1];
        assert_eq!(
            execute(&mut forth, &binary, "D+"),
            cells(left.wrapping_add(right))
        );
        assert_eq!(
            execute(&mut forth, &binary, "D-"),
            cells(left.wrapping_sub(right))
        );
        assert_eq!(execute(&mut forth, &binary, "DMIN"), cells(left.min(right)));
        assert_eq!(execute(&mut forth, &binary, "DMAX"), cells(left.max(right)));
        assert_eq!(
            execute(&mut forth, &binary, "D<"),
            [-i64::from(left < right)]
        );
        assert_eq!(
            execute(&mut forth, &binary, "DU<"),
            [-i64::from((left as u128) < (right as u128))]
        );
        assert_eq!(
            execute(&mut forth, &binary, "D="),
            [-i64::from(left == right)]
        );
        assert_eq!(
            execute(&mut forth, &unary, "DNEGATE"),
            cells(left.wrapping_neg())
        );
        assert_eq!(
            execute(&mut forth, &unary, "DABS"),
            cells(left.wrapping_abs())
        );
        assert_eq!(
            execute(&mut forth, &unary, "D2*"),
            cells(left.wrapping_mul(2))
        );
        assert_eq!(execute(&mut forth, &unary, "D2/"), cells(left >> 1));
        assert_eq!(execute(&mut forth, &unary, "D0<"), [-i64::from(left < 0)]);
        assert_eq!(execute(&mut forth, &unary, "D0="), [-i64::from(left == 0)]);
        assert_eq!(execute(&mut forth, &unary, "D>S"), [left as i64]);
        assert_eq!(
            execute(&mut forth, &[lo1, hi1, lo2], "M+"),
            cells(left.wrapping_add(i128::from(lo2)))
        );
        assert_eq!(execute(&mut forth, &[lo1], "S>D"), cells(i128::from(lo1)));
        assert_eq!(execute(&mut forth, &[lo1], "2/"), [lo1 >> 1]);
        assert_eq!(execute(&mut forth, &[lo1], "INVERT"), [!lo1]);
        assert_eq!(
            execute(&mut forth, &[lo1, lo2], "M*"),
            cells(i128::from(lo1) * i128::from(lo2))
        );
    }
    for (left, right) in [
        (i64::MIN, -1),
        (i64::MIN, i64::MIN),
        (i64::MIN, i64::MAX),
        (0, i64::MIN),
    ] {
        assert_eq!(
            execute(&mut forth, &[left, right], "M*"),
            cells(i128::from(left) * i128::from(right))
        );
    }
}

#[test]
fn source_control_words_link_branches_and_remain_compile_only() {
    let mut forth = Forth::new();
    forth
        .interpret(concat!(
            ": SPLIT BEGIN DUP 9 < WHILE DUP 4 < WHILE 1+ REPEAT 2 + THEN ; ",
            ": LEAVING 0 9 2 +DO I + I 4 = ?LEAVE LOOP 1 + ; ",
            ": EXITING 0 9 2 +DO I + I 4 = ?EXIT LOOP 500 + ; ",
            ": NESTED 2 FOR 1 FOR J 10 * I + NEXT NEXT ; ",
            "2 SPLIT 10 SPLIT LEAVING EXITING NESTED SEE WHILE SEE REPEAT SEE +DO"
        ))
        .unwrap();
    assert_eq!(forth.stack(), &[6, 10, 10, 9, 21, 20, 11, 10, 1, 0]);
    let decompiled = std::str::from_utf8(forth.output()).unwrap();
    for token in ["CS-ROLL", "AGAIN", "THEN", "POSTPONE (+DO)"] {
        assert!(decompiled.contains(token), "{decompiled}");
    }
    for word in [
        "WHILE", "REPEAT", "+DO", "U+DO", "-DO", "U-DO", "FOR", "?LEAVE", "?EXIT",
    ] {
        let error = forth.interpret(word).unwrap_err();
        assert_eq!(error.code, -14, "{word}");
        assert_eq!(error.detail(), Some(word));
    }
    for source in [
        ": BAD WHILE ;",
        ": BAD IF WHILE 1 THEN THEN ;",
        ": BAD BEGIN REPEAT ;",
        ": BAD 3 0 +DO ;",
    ] {
        assert_eq!(forth.interpret(source).unwrap_err().code, -22, "{source}");
    }
}

#[test]
fn derived_bits_preserve_extreme_counts_and_xchars_preserve_checked_bounds() {
    let mut forth = Forth::with_memory(MIN_MEMORY);
    let values = [
        0_i64,
        1,
        -1,
        i64::MIN,
        i64::MAX,
        0x81ea_0123_45ab_cdef_u64 as i64,
    ];
    for value in values {
        for count in [i64::MIN, -65_i64, -1, 0, 1, 63, 64, 65, i64::MAX] {
            let rotate = count.rem_euclid(64) as u32;
            let signed_shift = u32::try_from(count).unwrap_or(63).min(63);
            assert_eq!(
                execute(&mut forth, &[value, count], "ROL"),
                [value.rotate_left(rotate)]
            );
            assert_eq!(
                execute(&mut forth, &[value, count], "ROR"),
                [value.rotate_right(rotate)]
            );
            assert_eq!(
                execute(&mut forth, &[value, count], "ARSHIFT"),
                [value >> signed_shift]
            );
        }
        assert_eq!(
            execute(&mut forth, &[value], "CTZ"),
            [i64::from(value.trailing_zeros())]
        );
        assert_eq!(
            execute(&mut forth, &[value], "LOG2"),
            [63 - i64::from(value.leading_zeros())]
        );
    }
    let last = MIN_MEMORY - 1;
    forth
        .interpret(&format!(
            "CREATE SAMPLE 194 C, 163 C, SAMPLE XCHAR+ SAMPLE - SAMPLE 1 +X/STRING DROP SAMPLE - \
             SAMPLE 2 +X/STRING SWAP SAMPLE - SWAP -1 0 +X/STRING \
             194 {last} C! {last} XCHAR+ {last} - \
             {last} 2 +X/STRING SWAP {last} - SWAP \
             : BAD {last} 1+ 1 +X/STRING ; ' BAD CATCH SEE ROL SEE XCHAR+"
        ))
        .unwrap();
    assert_eq!(forth.stack(), &[2, 1, 2, 0, -1, 0, 1, 1, 1, -9]);
    let decompiled = std::str::from_utf8(forth.output()).unwrap();
    assert!(
        decompiled.contains("LSHIFT") && decompiled.contains("XC@+"),
        "{decompiled}"
    );
}

#[test]
fn source_words_have_execution_tokens_and_checked_double_store_is_atomic() {
    let mut forth = Forth::with_memory(MIN_MEMORY);
    forth
        .interpret("9 5 ' > EXECUTE CREATE counted 255 C, counted COUNT ROT")
        .unwrap();
    assert_eq!(forth.pop().unwrap(), -1);
    assert_eq!(forth.pop().unwrap(), 255);
    let character_addr = forth.pop().unwrap();
    forth.interpret("counted 1+ SEE >").unwrap();
    assert_eq!(forth.pop().unwrap(), character_addr);
    let see = std::str::from_utf8(forth.output()).unwrap();
    assert!(see.contains("SWAP") && see.contains('<'), "{see}");

    let last = MIN_MEMORY - 8;
    forth
        .interpret(&format!(
            "1234 {last} ! : fail 7 8 {last} 2! ; ' fail CATCH {last} @"
        ))
        .unwrap();
    assert_eq!(forth.stack(), &[-9, 1234]);
}
