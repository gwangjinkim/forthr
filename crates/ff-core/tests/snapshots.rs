use ff_core::{Code, Limits, Session, SnapshotError, Value, snapshot_hash};

#[test]
fn r003_snapshot_restores_historical_bindings_in_a_fresh_session() {
    let limits = Limits::default();
    let mut origin = Session::new(limits);
    origin
        .eval(": value ( -- i64 ) 1 ; : old ( -- i64 ) value ; : value ( -- i64 ) 2 ; 99 . 123")
        .unwrap();
    let snapshot = origin.snapshot().unwrap();
    let hash = snapshot_hash(&snapshot);
    let mut restored = Session::restore(&snapshot, Some(&hash), limits).unwrap();
    assert_ne!(origin.id(), restored.id());
    assert!(restored.stack().is_empty());
    assert_eq!(restored.snapshot().unwrap(), snapshot);
    let report = restored.eval("old value").unwrap();
    assert_eq!(report.stack, [Value::I64(1), Value::I64(2)]);
    assert!(report.output.is_empty());
    assert_eq!(
        Session::restore(&snapshot, Some("wrong"), limits).err(),
        Some(SnapshotError::TrustedHashMismatch)
    );
    assert_eq!(
        Session::restore(b"\0asm\x01\0\0\0", None, limits).err(),
        Some(SnapshotError::InvalidFormat)
    );
}

#[test]
fn traced_and_replayed_runtime_failure_retain_canonical_location() {
    let limits = Limits {
        trace_events: 3,
        ..Limits::default()
    };
    let mut original = Session::new(limits);
    original.eval(": divide ( -- i64 ) 2 0 / ;").unwrap();
    let snapshot = original.snapshot().unwrap();
    let trace = original.eval_traced("1 . divide").unwrap();
    let mut restored = Session::restore(&snapshot, None, limits).unwrap();
    let replay = restored.eval_traced("1 . divide").unwrap();
    assert!(trace.truncated && replay.truncated);
    assert_eq!(trace.events.len(), 3);
    assert_eq!(trace.events, replay.events);
    assert_eq!(trace.result, replay.result);
    let failure = trace.result.unwrap_err();
    assert_eq!(failure.code, Code::DivisionByZero);
    assert_eq!(failure.output, "1 ");
    let source = original.word_source(failure.word_version.unwrap()).unwrap();
    assert_eq!(&source[failure.span.start..failure.span.end], "/");
}
