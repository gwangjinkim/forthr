use ff_core::{Limits, Value, eval};
use std::process::Command;

#[test]
fn common_scalar_subset_matches_gforth_when_enabled() {
    let gforth = std::env::var_os("FF_GFORTH_ORACLE");
    for fixture in include_str!("../../../tests/fixtures/gforth-shared.tsv").lines() {
        let (source, expected) = fixture.split_once('\t').unwrap();
        let expected = expected.parse::<i64>().unwrap();
        assert_eq!(
            eval(source, Limits::default()).unwrap().stack,
            [Value::I64(expected)]
        );
        if let Some(gforth) = &gforth {
            let result = Command::new(gforth)
                .args(["-e", &format!("{source} . bye")])
                .output()
                .unwrap();
            assert!(result.status.success(), "{source}");
            assert_eq!(
                String::from_utf8(result.stdout)
                    .unwrap()
                    .trim()
                    .parse::<i64>(),
                Ok(expected),
                "{source}"
            );
        }
    }
}
