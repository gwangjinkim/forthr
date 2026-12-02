use ff_core::{Code, Error, Limits, Value, eval};

#[test]
fn h001_opaque_buffers_store_read_and_release() {
    let report = eval(
        "3 buf.new dup 0 42 buf.set dup 0 buf.get swap buf.free",
        Limits::default(),
    )
    .unwrap();
    assert_eq!(report.stack, [Value::I64(42)]);
    assert_eq!(report.effects.live_objects, 0);
    assert_eq!(report.effects.live_bytes, 0);
}

#[test]
fn buffer_effects_are_atomic_and_ordered() {
    let source = "1 . 1 buf.new dup buf.free -1 buf.get";
    let Err(Error::Runtime(failure)) = eval(source, Limits::default()) else {
        panic!("runtime")
    };
    assert_eq!(failure.code, Code::StaleHandle);
    assert_eq!(failure.effects.live_objects, 0);
    assert_eq!(failure.output, "1 ");
    let source = "2 buf.new 2 buf.get";
    let Err(Error::Runtime(failure)) = eval(source, Limits::default()) else {
        panic!("index")
    };
    assert_eq!(failure.code, Code::OutOfBounds);
    assert_eq!(failure.effects.live_bytes, 16);
    let source = "3 buf.new";
    let limits = Limits {
        heap_bytes: 0,
        fuel: 4,
        ..Limits::default()
    };
    let Err(Error::Runtime(failure)) = eval(source, limits) else {
        panic!("fuel")
    };
    assert_eq!(failure.code, Code::FuelExhausted);
    assert_eq!(failure.fuel_remaining, 2);
    let limits = Limits { fuel: 5, ..limits };
    let Err(Error::Runtime(failure)) = eval(source, limits) else {
        panic!("quota")
    };
    assert_eq!(failure.code, Code::HeapLimit);
    assert_eq!(failure.fuel_remaining, 0);
    assert_eq!(failure.effects.live_objects, 0);
}
