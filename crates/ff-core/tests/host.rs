use ff_core::{Code, HostSpec, Limits, Session, Signature, Type, Value};
use std::cell::Cell;
use std::rc::Rc;

fn register(session: &mut Session, calls: Rc<Cell<usize>>) {
    session
        .register_host(
            HostSpec {
                name: "score".into(),
                signature: Signature {
                    inputs: vec![],
                    outputs: vec![Type::I64],
                },
                capability: "record.read".into(),
                version: 1,
                max_cost: 3,
                deterministic: true,
            },
            |_| Ok(3),
            move |_| {
                calls.set(calls.get() + 1);
                Ok(vec![Value::I64(84)])
            },
        )
        .unwrap();
}

#[test]
fn host_capability_and_fuel_gate_callback_effects() {
    let mut session = Session::new(Limits {
        fuel: 8,
        ..Limits::default()
    });
    let calls = Rc::new(Cell::new(0));
    register(&mut session, Rc::clone(&calls));
    assert_eq!(
        session.check("score").diagnostic.unwrap().code,
        Code::CapabilityDenied
    );
    assert!(
        !session
            .check("")
            .applicable
            .iter()
            .any(|word| word.name == "score")
    );
    session.set_capability("record.read", true).unwrap();
    let module = session
        .compile(": evaluate ( -- i64 ) score ; evaluate", &[])
        .unwrap();
    let published = session.publish(module).unwrap();
    session.set_capability("record.read", false).unwrap();
    assert_eq!(
        session.run(&published, &[]).unwrap_err().code,
        Code::CapabilityDenied
    );
    assert_eq!(calls.get(), 0);
    session.set_capability("record.read", true).unwrap();
    assert_eq!(
        session.run(&published, &[]).unwrap().stack,
        [Value::I64(84)]
    );
    assert_eq!(calls.get(), 1);

    let mut low_fuel = Session::new(Limits {
        fuel: 3,
        ..Limits::default()
    });
    register(&mut low_fuel, Rc::clone(&calls));
    low_fuel.set_capability("record.read", true).unwrap();
    let module = low_fuel.compile("score", &[]).unwrap();
    let published = low_fuel.publish(module).unwrap();
    let failure = low_fuel.run(&published, &[]).unwrap_err();
    assert_eq!(failure.code, Code::FuelExhausted);
    assert_eq!(failure.fuel_remaining, 2);
    assert_eq!(calls.get(), 1);
}

#[test]
fn replacing_host_schema_cannot_rebind_verified_code() {
    let mut session = Session::new(Limits::default());
    let old = session.compile("2 3 +", &[]).unwrap();
    register(&mut session, Rc::new(Cell::new(0)));
    assert_eq!(
        session.publish(old).err().unwrap().code,
        Code::ContextMismatch
    );
}
