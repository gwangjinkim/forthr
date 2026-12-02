#![cfg(all(
    feature = "jit",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

use std::fmt::Write;

use ff_forth2012::{enable_jit, session, session_with_memory};

#[test]
fn interval_prefix_preserves_arm_depths_for_arbitrary_widths() {
    let rows: Vec<i64> = (0..36).map(|index| ((index * 179) % 101) - 50).collect();
    let mut setup = String::from("VARIABLE table-base VARIABLE search-key CREATE rows");
    for value in &rows {
        write!(setup, " {value} ,").unwrap();
    }
    setup.push_str(
        " rows table-base !
          : span BEGIN 2DUP < WHILE
            2DUP OVER - 1 RSHIFT + DUP CELLS table-base @ + @ search-key @ <
            IF 0 0 0 0 0 DROP DROP DROP DROP DROP 1+ ROT DROP SWAP
            ELSE SWAP DROP THEN
          REPEAT DROP ;
          : search ROT search-key ! span ;
          : fixed-span 2 33 search ;",
    );

    let mut reference = session();
    let mut native = session();
    enable_jit(&mut native).unwrap();
    reference.interpret(&setup).unwrap();
    native.interpret(&setup).unwrap();

    let mut cases = 0;
    for start in [0, 2] {
        for width in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 31, 32, 33] {
            for key in [i64::MIN, -2, 13, i64::MAX] {
                let (mut low, mut high) = (start, start + width);
                while low < high {
                    let mid = (low + high) / 2;
                    if rows[mid] < key {
                        low = mid + 1;
                    } else {
                        high = mid;
                    }
                }
                let call = format!("{key} {start} {} search", start + width);
                reference.interpret(&call).unwrap();
                native.interpret(&call).unwrap();
                assert_eq!(native.stack().last(), Some(&(low as i64)), "{call}");
                assert_eq!(native.stack(), reference.stack(), "{call}");
                assert_eq!(native.steps_used(), reference.steps_used(), "{call}");
                assert_eq!(native.max_depth(), reference.max_depth(), "{call}");
                cases += 1;
            }
        }
    }
    for key in [i64::MIN, -2, 13, i64::MAX] {
        let call = format!("{key} fixed-span");
        reference.interpret(&call).unwrap();
        native.interpret(&call).unwrap();
        assert_eq!(native.stack(), reference.stack(), "{call}");
        assert_eq!(native.steps_used(), reference.steps_used(), "{call}");
        assert_eq!(native.max_depth(), reference.max_depth(), "{call}");
        cases += 1;
    }
    let stats = native.native_stats().unwrap();
    assert_eq!(stats.executions, cases);
    assert_eq!(stats.retries, 0);
}

#[test]
fn fixed_wide_intervals_read_unaligned_runtime_cells_and_preserve_accounting() {
    let setup = "
        VARIABLE table-base VARIABLE search-key CREATE rows 80002 CELLS 1+ ALLOT
        rows 1+ table-base !
        : init-rows 80002 0 DO I 179 * 101 MOD 50 - table-base @ I CELLS + ! LOOP ;
        init-rows
        : span BEGIN 2DUP < WHILE
          2DUP OVER - 1 RSHIFT + DUP CELLS table-base @ + @ search-key @ <
          IF 0 0 0 0 0 DROP DROP DROP DROP DROP 1+ ROT DROP SWAP
          ELSE SWAP DROP THEN
        REPEAT DROP ;";
    let mut reference = session_with_memory(1 << 20);
    let mut native = session_with_memory(1 << 20);
    reference.interpret(setup).unwrap();
    native.interpret(setup).unwrap();
    enable_jit(&mut native).unwrap();
    let words = "
        : perfect search-key ! 2 65537 span ;
        : irregular search-key ! 2 80002 span ;";
    reference.interpret(words).unwrap();
    native.interpret(words).unwrap();

    let mut cases = 0;
    for (word, high) in [("perfect", 65_537), ("irregular", 80_002)] {
        let pivot = (2 + high) / 2;
        for edit in [false, true] {
            if edit {
                let change = format!("777 table-base @ {pivot} CELLS + !");
                reference.interpret(&change).unwrap();
                native.interpret(&change).unwrap();
            }
            for key in [i64::MIN, -2, 13, i64::MAX] {
                let (mut low, mut high) = (2, high);
                while low < high {
                    let mid = (low + high) / 2;
                    let value = if edit && mid == pivot {
                        777
                    } else {
                        mid * 179 % 101 - 50
                    };
                    if value < key {
                        low = mid + 1;
                    } else {
                        high = mid;
                    }
                }
                let call = format!("{key} {word}");
                reference.interpret(&call).unwrap();
                native.interpret(&call).unwrap();
                assert_eq!(native.stack().last(), Some(&low), "{call}, edit {edit}");
                assert_eq!(native.stack(), reference.stack(), "{call}, edit {edit}");
                assert_eq!(native.steps_used(), reference.steps_used(), "{call}");
                assert_eq!(native.max_depth(), reference.max_depth(), "{call}");
                cases += 1;
            }
        }
        let restore = format!("{} table-base @ {pivot} CELLS + !", pivot * 179 % 101 - 50);
        reference.interpret(&restore).unwrap();
        native.interpret(&restore).unwrap();
    }
    let stats = native.native_stats().unwrap();
    assert_eq!(stats.executions, cases);
    assert_eq!(stats.retries, 0);
}

#[test]
fn grouped_search_preserves_suffix_order_and_retries_for_an_alias() {
    let definitions = "
        VARIABLE key-base VARIABLE query-base VARIABLE query-key
        CREATE keys 257 CELLS 1+ ALLOT
        CREATE queries 33 CELLS 1+ ALLOT
        : init-keys 257 0 DO I 2 * keys 1+ I CELLS + ! LOOP ;
        init-keys
        : find-rank SWAP query-key ! 0 SWAP
          BEGIN 2DUP < WHILE
            2DUP OVER - 1 RSHIFT + DUP CELLS key-base @ + @ query-key @ <
            IF 1+ ROT DROP SWAP ELSE SWAP DROP THEN
          REPEAT DROP ;
        : run-queries SWAP key-base ! SWAP query-base !
          0 SWAP 257 SWAP 0 ?DO
            query-base @ I CELLS + @ OVER find-rank
            1+ I 1+ * ROT 5 * + SWAP
          LOOP DROP ;";
    let mut reference = session();
    let mut native = session();
    reference.interpret(definitions).unwrap();
    // Compile the candidate after enabling the JIT, independently of setup.
    let (setup, run) = definitions.split_once(": run-queries").unwrap();
    native.interpret(setup).unwrap();
    enable_jit(&mut native).unwrap();
    native.interpret(&format!(": run-queries{run}")).unwrap();

    let query_keys = [
        -1, 61, 600, 2, 9, 11, 0, 13, 508, 512, 17, 256, -20, 419, 32, 7, 88, 440, 19, 26, 5, 510,
        99, -8, 236, 15, 1024, 12, 61, 2, 303, 128, 128,
    ];
    for forth in [&mut reference, &mut native] {
        forth.interpret("-100 query-key !").unwrap();
        for (index, key) in query_keys.into_iter().enumerate() {
            forth
                .interpret(&format!("{key} queries 1+ {index} CELLS + !"))
                .unwrap();
        }
    }
    let mut expected = [0i64, -100];
    for count in 0..=query_keys.len() {
        if let Some(index) = count.checked_sub(1) {
            let query = query_keys[index];
            let rank = (0..257).position(|cell| cell * 2 >= query).unwrap_or(257);
            let term = (rank as i64 + 1) * count as i64;
            expected = [expected[0].wrapping_mul(5).wrapping_add(term), query];
        }
        let call = format!("queries 1+ keys 1+ {count} run-queries query-key @");
        reference.interpret(&call).unwrap();
        native.interpret(&call).unwrap();
        assert_eq!(native.stack().last_chunk::<2>(), Some(&expected), "{call}");
        assert_eq!(native.stack(), reference.stack());
        assert_eq!(native.steps_used(), reference.steps_used(), "{call}");
        assert_eq!(native.max_depth(), reference.max_depth(), "{call}");
    }
    let before = native.native_stats().unwrap();
    assert_eq!(before.executions, (query_keys.len() + 1) as u64);
    assert_eq!(before.retries, 0);

    // The second unaligned query overlaps the key store by one byte. It
    // has to see the write of the first key before the search can use it.
    let aliased = "72057594037927936 query-key ! query-key 1- keys 1+ 2 run-queries query-key @";
    reference.interpret(aliased).unwrap();
    native.interpret(aliased).unwrap();
    assert_eq!(native.stack(), reference.stack());
    assert_eq!(native.steps_used(), reference.steps_used());
    assert_eq!(native.max_depth(), reference.max_depth());
    assert!(native.native_stats().unwrap().retries > before.retries);
}
