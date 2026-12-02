use std::collections::BTreeSet;
use std::fmt::Debug;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use ff_core::{Limits, PublishedModule, Report, Session, TraceReport, Type, Value, snapshot_hash};
use serde::{Deserialize, Serialize};

const POLICIES: &str = include_str!("../../../examples/single-cell-qc/policies.fth");
const BASELINE: &str = "baseline-qc";
const CANDIDATE: &str = "candidate-qc";
const INPUT_TYPES: [Type; 3] = [Type::I64; 3];
const FUEL_LIMIT: u64 = 64;
const METRICS_HEADER: &str = "barcode\tdetected_genes\ttotal_umis\tmitochondrial_umis";
const RESULTS_HEADER: &str = "barcode\tdetected_genes\ttotal_umis\tmitochondrial_umis\tmitochondrial_percent\tbaseline_keep\tcandidate_keep\tbaseline_reason\tcandidate_reason\tbaseline_fuel\tcandidate_fuel";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    barcode: String,
    detected_genes: i64,
    total_umis: i64,
    mitochondrial_umis: i64,
}

impl Cell {
    fn validate(&self) -> io::Result<()> {
        let valid_barcode = self.barcode.split_once('-').is_some_and(|(bases, suffix)| {
            !bases.is_empty()
                && bases
                    .bytes()
                    .all(|base| matches!(base, b'A' | b'C' | b'G' | b'T'))
                && suffix.bytes().all(|byte| byte.is_ascii_digit())
                && suffix.parse::<u32>().is_ok_and(|index| index > 0)
        });
        if !valid_barcode
            || self.total_umis <= 0
            || self.total_umis > i64::MAX / 100
            || !(1..=self.total_umis).contains(&self.detected_genes)
            || !(0..=self.total_umis).contains(&self.mitochondrial_umis)
        {
            return Err(invalid(format!(
                "invalid metrics for barcode {:?}",
                self.barcode
            )));
        }
        Ok(())
    }

    fn inputs(&self) -> [Value; 3] {
        [
            Value::I64(self.detected_genes),
            Value::I64(self.total_umis),
            Value::I64(self.mitochondrial_umis),
        ]
    }

    fn mitochondrial_percent(&self) -> f64 {
        100.0 * self.mitochondrial_umis as f64 / self.total_umis as f64
    }

    fn oracle(&self, threshold: i64) -> [bool; 3] {
        let genes_pass = self.detected_genes > 200 && self.detected_genes < 2500;
        let mito_pass = i128::from(self.mitochondrial_umis) * 100
            < i128::from(self.total_umis) * i128::from(threshold);
        [genes_pass, mito_pass, genes_pass && mito_pass]
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Outcome {
    genes_pass: bool,
    mitochondrial_pass: bool,
    keep: bool,
    fuel_used: u64,
}

impl Outcome {
    fn checked(cell: &Cell, report: &Report, threshold: i64) -> io::Result<Self> {
        let [
            Value::Bool(genes_pass),
            Value::Bool(mitochondrial_pass),
            Value::Bool(keep),
        ] = report.stack.as_slice()
        else {
            return Err(invalid("expected three Forth Boolean results"));
        };
        if [*genes_pass, *mitochondrial_pass, *keep] != cell.oracle(threshold) {
            return Err(invalid(format!(
                "independent QC check disagreed for {}",
                cell.barcode
            )));
        }
        Ok(Self {
            genes_pass: *genes_pass,
            mitochondrial_pass: *mitochondrial_pass,
            keep: *keep,
            fuel_used: report.fuel_used,
        })
    }

    fn reason(&self) -> &'static str {
        match (self.genes_pass, self.mitochondrial_pass) {
            (true, true) => "pass",
            (false, true) => "gene_count_outside_band",
            (true, false) => "mitochondrial_limit",
            (false, false) => "gene_count_and_mitochondrial_limits",
        }
    }
}

#[derive(PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecordedRun {
    outcome: Outcome,
    mitochondrial_word_version: usize,
    mitochondrial_word_source: String,
    trace_events: usize,
    trace_sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReplayBundle {
    schema_version: u32,
    metric_table_sha256: String,
    cell: Cell,
    cell_sha256: String,
    fuel_limit: u64,
    dictionary_sha256: String,
    dictionary_snapshot: String,
    baseline: RecordedRun,
    candidate: RecordedRun,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn checked<T, E: Debug>(result: Result<T, E>) -> io::Result<T> {
    result.map_err(|error| invalid(format!("{error:?}")))
}

fn limits() -> Limits {
    Limits {
        fuel: FUEL_LIMIT,
        ..Limits::default()
    }
}

fn publish(session: &mut Session, name: &str) -> io::Result<PublishedModule> {
    let verified = checked(session.compile(name, &INPUT_TYPES))?;
    checked(session.publish(verified))
}

fn policies() -> io::Result<Session> {
    let mut session = Session::new(limits());
    checked(session.eval(POLICIES))?;
    Ok(session)
}

fn load_metrics(path: &Path) -> io::Result<(Vec<Cell>, String)> {
    let bytes = fs::read(path)?;
    let hash = snapshot_hash(&bytes);
    let mut lines = std::str::from_utf8(&bytes)
        .map_err(io::Error::other)?
        .lines();
    if lines.next() != Some(METRICS_HEADER) {
        return Err(invalid("unexpected metrics table header"));
    }
    let mut barcodes = BTreeSet::new();
    let mut cells = Vec::new();
    for (line, row) in lines.enumerate() {
        let [barcode, genes, total, mitochondrial] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| invalid(format!("expected four fields on line {}", line + 2)))?;
        let count = |field: &str| {
            field
                .parse::<i64>()
                .map_err(|_| invalid(format!("invalid integer on line {}", line + 2)))
        };
        let cell = Cell {
            barcode: barcode.to_owned(),
            detected_genes: count(genes)?,
            total_umis: count(total)?,
            mitochondrial_umis: count(mitochondrial)?,
        };
        cell.validate()?;
        if !barcodes.insert(cell.barcode.clone()) {
            return Err(invalid(format!("duplicate barcode {}", cell.barcode)));
        }
        cells.push(cell);
    }
    if cells.is_empty() {
        return Err(invalid("metrics table has no cells"));
    }
    cells.sort_unstable_by(|left, right| left.barcode.cmp(&right.barcode));
    Ok((cells, hash))
}

fn result_line(cell: &Cell, baseline: &Outcome, candidate: &Outcome) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{:.8}\t{}\t{}\t{}\t{}\t{}\t{}",
        cell.barcode,
        cell.detected_genes,
        cell.total_umis,
        cell.mitochondrial_umis,
        cell.mitochondrial_percent(),
        baseline.keep,
        candidate.keep,
        baseline.reason(),
        candidate.reason(),
        baseline.fuel_used,
        candidate.fuel_used,
    )
}

fn record(
    session: &mut Session,
    module: &PublishedModule,
    cell: &Cell,
    threshold: i64,
) -> io::Result<(RecordedRun, TraceReport)> {
    let trace = session.run_traced(module, &cell.inputs());
    let report = trace
        .result
        .as_ref()
        .map_err(|error| invalid(format!("{error:?}")))?;
    if trace.truncated {
        return Err(invalid("QC trace was truncated"));
    }
    let version = trace
        .events
        .iter()
        .filter_map(|event| event.word_version)
        .find(|&version| {
            session
                .word_version(version)
                .is_some_and(|info| info.name == "mt-limit")
        })
        .ok_or_else(|| invalid("trace did not reach the mitochondrial limit word"))?;
    let source = session
        .word_source(version)
        .ok_or_else(|| invalid("missing historical word source"))?;
    Ok((
        RecordedRun {
            outcome: Outcome::checked(cell, report, threshold)?,
            mitochondrial_word_version: version,
            mitochondrial_word_source: source.to_owned(),
            trace_events: trace.events.len(),
            trace_sha256: snapshot_hash(&serde_json::to_vec(&trace.events)?),
        },
        trace,
    ))
}

fn compare(input: &Path, output: &Path, barcode: Option<&str>) -> io::Result<()> {
    let (cells, metric_table_sha256) = load_metrics(input)?;
    let mut selected = barcode
        .map(|name| {
            cells
                .iter()
                .find(|cell| cell.barcode == name)
                .ok_or_else(|| invalid(format!("barcode {name} is absent from the metric table")))
        })
        .transpose()?;
    let mut session = policies()?;
    let baseline_module = publish(&mut session, BASELINE)?;
    let candidate_module = publish(&mut session, CANDIDATE)?;
    fs::create_dir_all(output)?;
    let mut all = BufWriter::new(File::create(output.join("all_cells.tsv"))?);
    let mut changed = BufWriter::new(File::create(output.join("changed_cells.tsv"))?);
    writeln!(all, "{RESULTS_HEADER}")?;
    writeln!(changed, "{RESULTS_HEADER}")?;
    let mut transitions = [0; 4];
    for cell in &cells {
        let old = Outcome::checked(
            cell,
            &checked(session.run(&baseline_module, &cell.inputs()))?,
            5,
        )?;
        let new = Outcome::checked(
            cell,
            &checked(session.run(&candidate_module, &cell.inputs()))?,
            10,
        )?;
        transitions[usize::from(old.keep) * 2 + usize::from(new.keep)] += 1;
        let line = result_line(cell, &old, &new);
        writeln!(all, "{line}")?;
        if old.keep != new.keep {
            writeln!(changed, "{line}")?;
            if selected.is_none() {
                selected = Some(cell);
            }
        }
    }
    all.flush()?;
    changed.flush()?;
    let [fail_both, fail_to_keep, keep_to_fail, keep_both] = transitions;
    let baseline_kept = keep_to_fail + keep_both;
    let candidate_kept = fail_to_keep + keep_both;
    println!(
        "Checked {} cells against independent Rust predicates.",
        cells.len()
    );
    println!("Baseline kept {baseline_kept}, candidate kept {candidate_kept}.");
    println!(
        "Failed both {fail_both}, passed both {keep_both}, fail to keep {fail_to_keep}, keep to fail {keep_to_fail}."
    );
    let cell = selected.unwrap_or(&cells[0]);
    let snapshot = checked(session.snapshot())?;
    let (baseline, baseline_trace) = record(&mut session, &baseline_module, cell, 5)?;
    let (candidate, candidate_trace) = record(&mut session, &candidate_module, cell, 10)?;
    let bundle = ReplayBundle {
        schema_version: 1,
        metric_table_sha256,
        cell: cell.clone(),
        cell_sha256: snapshot_hash(&serde_json::to_vec(cell)?),
        fuel_limit: FUEL_LIMIT,
        dictionary_sha256: snapshot_hash(&snapshot),
        dictionary_snapshot: String::from_utf8(snapshot).map_err(io::Error::other)?,
        baseline,
        candidate,
    };
    let mut file = BufWriter::new(File::create(output.join("replay.json"))?);
    serde_json::to_writer_pretty(&mut file, &bundle)?;
    writeln!(file)?;
    file.flush()?;
    let trace = serde_json::json!({ "baseline": baseline_trace, "candidate": candidate_trace });
    let mut file = BufWriter::new(File::create(output.join("replay_trace.json"))?);
    serde_json::to_writer_pretty(&mut file, &trace)?;
    writeln!(file)?;
    file.flush()?;
    println!("Recorded a replay for {}.", cell.barcode);
    Ok(())
}

fn replay(path: &Path) -> io::Result<()> {
    let bundle: ReplayBundle = serde_json::from_slice(&fs::read(path)?)?;
    if bundle.schema_version != 1 || bundle.fuel_limit != FUEL_LIMIT {
        return Err(invalid("unsupported replay version or fuel profile"));
    }
    bundle.cell.validate()?;
    if snapshot_hash(&serde_json::to_vec(&bundle.cell)?) != bundle.cell_sha256 {
        return Err(invalid(
            "recorded cell metrics do not match the input digest",
        ));
    }
    let mut session = checked(Session::restore(
        bundle.dictionary_snapshot.as_bytes(),
        Some(&bundle.dictionary_sha256),
        limits(),
    ))?;
    let baseline = publish(&mut session, BASELINE)?;
    let candidate = publish(&mut session, CANDIDATE)?;
    let (old, _) = record(&mut session, &baseline, &bundle.cell, 5)?;
    let (new, _) = record(&mut session, &candidate, &bundle.cell, 10)?;
    if old != bundle.baseline || new != bundle.candidate {
        return Err(invalid("recorded verdict, fuel, source or trace differs"));
    }
    let cell = &bundle.cell;
    println!(
        "{} has {} detected genes and {} mitochondrial UMIs out of {} ({:.4}%).",
        cell.barcode,
        cell.detected_genes,
        cell.mitochondrial_umis,
        cell.total_umis,
        cell.mitochondrial_percent(),
    );
    for (name, run) in [(BASELINE, &old), (CANDIDATE, &new)] {
        let verdict = if run.outcome.keep { "keep" } else { "exclude" };
        println!(
            "{name} returned {verdict} ({}) using {} fuel.",
            run.outcome.reason(),
            run.outcome.fuel_used
        );
        println!(
            "  mt-limit version {} executed {}",
            run.mitochondrial_word_version, run.mitochondrial_word_source
        );
        println!(
            "  All {} trace events matched SHA-256 {}.",
            run.trace_events, run.trace_sha256
        );
    }
    #[cfg(any(feature = "jit", feature = "wasm"))]
    for (module, expected, threshold) in
        [(&baseline, &old.outcome, 5), (&candidate, &new.outcome, 10)]
    {
        let program = checked(session.scalar_program(module))?;
        #[cfg(feature = "jit")]
        {
            let native = checked(ff_cranelift::compile(&program))?;
            let report = checked(native.run(&cell.inputs(), limits()))?;
            if Outcome::checked(cell, &report, threshold)? != *expected {
                return Err(invalid("Cranelift replay differed"));
            }
        }
        #[cfg(feature = "wasm")]
        {
            let report = checked(ff_wasm::run(&program, &cell.inputs(), limits()))?;
            if Outcome::checked(cell, &report, threshold)? != *expected {
                return Err(invalid("Wasmtime replay differed"));
            }
        }
    }
    #[cfg(feature = "jit")]
    println!("Cranelift matched both verdicts, reasons, and fuel counts.");
    #[cfg(feature = "wasm")]
    println!("Wasmtime matched both verdicts, reasons, and fuel counts.");
    Ok(())
}

fn main() -> io::Result<()> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    match arguments.as_slice() {
        [command, metrics, output] if command == "compare" => {
            compare(Path::new(metrics), Path::new(output), None)
        }
        [command, metrics, output, barcode] if command == "compare" => {
            compare(Path::new(metrics), Path::new(output), Some(barcode))
        }
        [command, bundle] if command == "replay" => replay(Path::new(bundle)),
        _ => Err(invalid(
            "usage: single_cell_qc compare METRICS.tsv OUTPUT_DIR [BARCODE] | replay REPLAY.json",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_real_cell_replays_without_the_count_matrix() -> io::Result<()> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/single-cell-qc/replay-example.json");
        replay(&fixture)
    }

    #[test]
    fn strict_boundaries_and_versioned_thresholds() -> io::Result<()> {
        let mut session = policies()?;
        let baseline = publish(&mut session, BASELINE)?;
        let candidate = publish(&mut session, CANDIDATE)?;
        for (genes, mito, expected) in [
            (200, 49, (false, false)),
            (201, 49, (true, true)),
            (1000, 50, (false, true)),
            (1000, 99, (false, true)),
            (1000, 100, (false, false)),
            (2499, 49, (true, true)),
            (2500, 49, (false, false)),
        ] {
            let cell = Cell {
                barcode: "ACGT-1".to_owned(),
                detected_genes: genes,
                total_umis: if genes > 1000 { 3000 } else { 1000 },
                mitochondrial_umis: if genes > 1000 { 3 * mito } else { mito },
            };
            cell.validate()?;
            let old = checked(session.run(&baseline, &cell.inputs()))?;
            let new = checked(session.run(&candidate, &cell.inputs()))?;
            assert_eq!(
                (old.stack[2], new.stack[2]),
                (Value::Bool(expected.0), Value::Bool(expected.1))
            );
        }
        Ok(())
    }
}
