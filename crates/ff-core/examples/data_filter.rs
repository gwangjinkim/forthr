use ff_core::{Code, HostSpec, Limits, Session, Signature, Type, Value};

fn main() -> Result<(), String> {
    let mut session = Session::new(Limits::default());
    session
        .register_host(
            HostSpec {
                name: "record.score".into(),
                signature: Signature {
                    inputs: vec![],
                    outputs: vec![Type::I64],
                },
                capability: "record.read".into(),
                version: 1,
                max_cost: 1,
                deterministic: true,
            },
            |_| Ok(1),
            |_| Ok(vec![Value::I64(84)]),
        )
        .map_err(|code| format!("{code:?}"))?;
    session
        .set_capability("record.read", true)
        .map_err(|code| format!("{code:?}"))?;
    let verified = session
        .compile(
            ": accept ( bool -- bool ) if record.score 70 >= else false then ; accept",
            &[Type::Bool],
        )
        .map_err(|error| format!("{error:?}"))?;
    let published = session
        .publish(verified)
        .map_err(|error| format!("{error:?}"))?;
    let enabled = session
        .run(&published, &[Value::Bool(true)])
        .map_err(|error| format!("{error:?}"))?;
    let disabled = session
        .run(&published, &[Value::Bool(false)])
        .map_err(|error| format!("{error:?}"))?;
    assert_eq!(enabled.stack, [Value::Bool(true)]);
    assert_eq!(enabled.effects.host_calls, 1);
    assert_eq!(disabled.stack, [Value::Bool(false)]);
    assert_eq!(disabled.effects.host_calls, 0);
    session
        .set_capability("record.read", false)
        .map_err(|code| format!("{code:?}"))?;
    let denied = session
        .run(&published, &[Value::Bool(true)])
        .expect_err("revoked callback");
    assert_eq!(denied.code, Code::CapabilityDenied);
    println!("score=84 enabled=true accepted=true");
    println!("score=84 enabled=false accepted=false");
    Ok(())
}
