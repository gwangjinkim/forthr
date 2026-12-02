use ff_core::{CheckState, Code, Error, Limits, Session, Value};

#[test]
fn scripted_repair_corpus_uses_frozen_expected_values() {
    for fixture in include_str!("../../../tests/fixtures/feedback.tsv").lines() {
        let [task, first, repair, expected]: [&str; 4] = fixture
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("frozen task row");
        let mut session = Session::new(Limits {
            call_frames: 16,
            ..Limits::default()
        });
        let expected = expected
            .parse::<i64>()
            .map_or_else(|_| Value::Bool(expected.parse().unwrap()), Value::I64);
        let feedback = session.check(first);
        if task == "recursion" {
            assert_eq!(feedback.state, CheckState::Verified);
            let Err(Error::Runtime(error)) = session.eval(first) else {
                panic!("a type-correct program can fail: {task}");
            };
            assert_eq!(error.code, Code::CallDepthLimit);
            session = Session::new(session.limits());
        } else {
            assert_eq!(feedback.state, CheckState::Invalid, "{task}");
            assert!(feedback.diagnostic.is_some(), "{task}");
        }
        assert_eq!(session.eval(repair).unwrap().stack, [expected], "{task}");
    }
}
