#![cfg(all(
    feature = "jit",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

use ff_forth2012::{enable_jit, session};

#[test]
fn weighted_reductions_preserve_cells_steps_and_path_depth() {
    for predicate in ["<", ">", "<=", ">=", "U<", "U>", "U<=", "U>=", "=", "<>"] {
        let mut interpreted = session();
        let mut native = session();
        enable_jit(&mut native).unwrap();
        let source = format!(
            ": SCAN-STEP OVER OVER {predicate} IF
                 7 11 13 + + DROP ROT 3 + ROT ROT
             ELSE ROT 2 - ROT ROT THEN 1- ;
             : WEIGHTED-SCAN BEGIN DUP 0> WHILE SCAN-STEP REPEAT ;"
        );
        for forth in [&mut interpreted, &mut native] {
            forth.interpret(&source).unwrap();
        }
        let cases = [
            (i64::MAX - 1, 2i64, 5i64),
            (i64::MIN + 1, i64::MAX, 5),
            (10, i64::MIN, 5),
            (10, -1, 5),
            (10, 1, 5),
            (10, 5, 5),
            (10, 2, 0),
            (10, 2, i64::MIN),
        ];
        for (acc, cutoff, count) in cases {
            let outcome = (1..=count).fold(acc, |sum, index| {
                let matches = match predicate {
                    "<" => cutoff < index,
                    ">" => cutoff > index,
                    "<=" => cutoff <= index,
                    ">=" => cutoff >= index,
                    "U<" => (cutoff as u64) < (index as u64),
                    "U>" => (cutoff as u64) > (index as u64),
                    "U<=" => (cutoff as u64) <= (index as u64),
                    "U>=" => (cutoff as u64) >= (index as u64),
                    "=" => cutoff == index,
                    "<>" => cutoff != index,
                    _ => unreachable!(),
                };
                sum.wrapping_add(if matches { 3 } else { -2 })
            });
            let input = format!("999 {acc} {cutoff} {count} WEIGHTED-SCAN");
            for forth in [&mut interpreted, &mut native] {
                forth.interpret(&input).unwrap();
                assert_eq!(forth.stack(), &[999, outcome, cutoff, count.min(0)]);
            }
            assert_eq!(native.steps_used(), interpreted.steps_used(), "{input}");
            assert_eq!(native.max_depth(), interpreted.max_depth(), "{input}");
            for forth in [&mut interpreted, &mut native] {
                for _ in 0..4 {
                    forth.pop().unwrap();
                }
            }
        }
        let stats = native.native_stats().unwrap();
        assert_eq!(stats.executions, cases.len() as u64);
        assert_eq!(stats.retries, 0);
    }
}
