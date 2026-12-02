#![cfg(all(
    feature = "jit",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

use ff_forth2012::{Forth, MemoryFs, enable_jit, session, session_with_memory};

const SCAN: &str = ": row-score ( row index -- score )
    1+ SWAP DUP @ 3 * OVER CELL+ @ 7 * + SWAP 2 CELLS + @ * * DUP 0< 3 AND + ;
    : scan-between ( rows limit start -- score )
        0 -ROT ?DO OVER I 3 * CELLS + I row-score + LOOP NIP ;
    : scan ( rows count -- score ) 0 scan-between ;";

fn load_rows(forth: &mut Forth, offset: usize, rows: &[[i64; 3]]) {
    let bytes: Vec<_> = rows
        .iter()
        .flatten()
        .flat_map(|cell| cell.to_le_bytes())
        .collect();
    let length = bytes.len();
    let files = MemoryFs::new();
    files.insert("scan.bin", bytes).unwrap();
    forth.set_file_system(Box::new(files)).unwrap();
    forth
        .interpret(&format!(
            "CREATE scan-storage {} ALLOT
         : scan-base scan-storage {offset} + ;
         : read-rows S\" scan.bin\" R/O BIN OPEN-FILE THROW >R
             scan-base {length} R@ READ-FILE THROW {length} <> IF -1 THROW THEN
             R> CLOSE-FILE THROW ; read-rows",
            length + offset,
        ))
        .unwrap();
}

fn oracle(rows: &[[i64; 3]], start: usize) -> i64 {
    rows.iter()
        .enumerate()
        .fold(0i64, |sum, (index, &[a, b, c])| {
            let term = a.wrapping_mul(3).wrapping_add(b.wrapping_mul(7));
            let weighted = term
                .wrapping_mul(c)
                .wrapping_mul((start + index + 1) as i64);
            sum.wrapping_add(weighted.wrapping_add(if weighted < 0 { 3 } else { 0 }))
        })
}

#[test]
fn scans_runtime_rows_at_aligned_and_unaligned_addresses() {
    let original = [
        [i64::MAX, 3, -11],
        [i64::MIN, -17, 19],
        [-23, 29, i64::MAX],
        [31, i64::MIN, 0],
        [-37, 41, -43],
        [47, -53, 59],
        [61, -67, i64::MIN],
    ];
    for offset in [0, 1] {
        let mut interpreted = session();
        let mut native = session();
        for forth in [&mut interpreted, &mut native] {
            load_rows(forth, offset, &original);
        }
        enable_jit(&mut native).unwrap();
        for forth in [&mut interpreted, &mut native] {
            forth.interpret(SCAN).unwrap();
        }
        let mut rows = original;
        let ranges = [0..0, 0..1, 0..2, 2..5, 2..6, 1..7, 0..7, 0..7];
        let cases = ranges.len();
        for (case, range) in ranges.into_iter().enumerate() {
            let expected = oracle(&rows[range.clone()], range.start);
            let input = format!("913 scan-base {} {} scan-between", range.end, range.start);
            for forth in [&mut interpreted, &mut native] {
                forth.interpret(&input).unwrap();
                assert_eq!(forth.stack(), &[913, expected], "{input}");
            }
            assert_eq!(native.steps_used(), interpreted.steps_used(), "{input}");
            assert_eq!(native.max_depth(), interpreted.max_depth(), "{input}");
            for forth in [&mut interpreted, &mut native] {
                forth.pop().unwrap();
                forth.pop().unwrap();
            }
            // Change the backing bytes while keeping the compiled scan cached.
            if case + 2 == cases {
                rows[6][2] = 321;
                for forth in [&mut interpreted, &mut native] {
                    forth.interpret("321 scan-base 20 CELLS + !").unwrap();
                }
            }
        }
        assert_eq!(native.native_words(), &["SCAN-BETWEEN"]);
        let stats = native.native_stats().unwrap();
        assert_eq!(stats.executions, cases as u64);
        assert_eq!(stats.retries, 0);
    }
}

#[test]
fn scan_span_rejects_a_wrapped_base_and_replays_the_valid_read() {
    let rows = [[i64::MIN, 17, 23]];
    let mut interpreted = session_with_memory(forthling::MIN_MEMORY);
    let mut native = session_with_memory(forthling::MIN_MEMORY);
    for forth in [&mut interpreted, &mut native] {
        load_rows(forth, 1, &rows);
    }
    enable_jit(&mut native).unwrap();
    for forth in [&mut interpreted, &mut native] {
        forth.interpret(SCAN).unwrap();
        // The supplied base is negative, but adding the first index's
        // wrapping byte offset produces the original unaligned address.
        forth
            .interpret("913 scan-base 4096 3 * CELLS - 4097 4096 scan-between")
            .unwrap();
        assert_eq!(forth.stack(), &[913, oracle(&rows, 4096)]);
    }
    assert_eq!(native.steps_used(), interpreted.steps_used());
    assert_eq!(native.max_depth(), interpreted.max_depth());
    let stats = native.native_stats().unwrap();
    assert_eq!(stats.retries, 1);
    assert!(native.native_words().contains(&"SCAN-BETWEEN"));
}

#[test]
fn scans_skip_empty_ranges_and_report_invalid_addresses_after_retry() {
    let mut interpreted = session_with_memory(forthling::MIN_MEMORY);
    let mut native = session_with_memory(forthling::MIN_MEMORY);
    enable_jit(&mut native).unwrap();
    let end = forthling::MIN_MEMORY;
    let boundary_row = [[2, -3, 5]];
    for forth in [&mut interpreted, &mut native] {
        forth.interpret(SCAN).unwrap();
        forth.interpret("913 -1 0 scan").unwrap();
        assert_eq!(forth.stack(), &[913, 0]);
        forth
            .interpret(&format!(
                "2 {} ! -3 {} ! 5 {} ! {} 1 scan",
                end - 24,
                end - 16,
                end - 8,
                end - 24,
            ))
            .unwrap();
        assert_eq!(forth.stack(), &[913, 0, oracle(&boundary_row, 0)]);
    }
    assert_eq!(native.steps_used(), interpreted.steps_used());
    assert_eq!(native.max_depth(), interpreted.max_depth());
    assert_eq!(native.native_stats().unwrap().retries, 0);

    // The first row starts in bounds in both cases. Fail once on the next
    // row, then on the third field of an otherwise readable row.
    for (offset, count) in [(24, 2), (16, 1)] {
        let retries = native.native_stats().unwrap().retries;
        let input = format!("{} {count} scan", end - offset);
        let expected = interpreted.interpret(&input).unwrap_err();
        let actual = native.interpret(&input).unwrap_err();
        assert_eq!(actual.code, -9);
        assert_eq!(actual.code, expected.code);
        assert_eq!(actual.detail(), expected.detail());
        assert_eq!(native.stack(), interpreted.stack());
        assert_eq!(native.steps_used(), interpreted.steps_used());
        assert_eq!(native.max_depth(), interpreted.max_depth());
        assert!(native.native_stats().unwrap().retries > retries);
    }
}
