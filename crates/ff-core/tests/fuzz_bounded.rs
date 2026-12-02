use ff_core::{Limits, Session};

#[test]
fn malformed_programs_and_snapshot_bytes_are_bounded() {
    let limits = Limits {
        source_bytes: 512,
        tokens: 128,
        nesting: 8,
        operations: 128,
        compile_work: 1024,
        fuel: 120,
        snapshot_bytes: 1024,
        trace_events: 12,
        ..Limits::default()
    };
    let session = Session::new(limits);
    let mut seed = 0x6abc_cafe_f012_u64;
    let fragments = [
        ":",
        ";",
        "(",
        ")",
        " true ",
        " 12 ",
        " if ",
        " else ",
        " then ",
        " begin ",
        " while ",
        " repeat ",
        " recurse ",
        " drop ",
        "\\",
        "é",
        " ",
        "\n",
    ];
    for index in 0..2048 {
        let mut source = String::new();
        for _ in 0..index % 67 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            source.push_str(fragments[seed as usize % fragments.len()]);
        }
        let _ = session.check(&source);
        let _ = Session::restore(source.as_bytes(), None, limits);
    }
}
