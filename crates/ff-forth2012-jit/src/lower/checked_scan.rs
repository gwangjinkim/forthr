use super::{Lower, MAX_NATIVE_STEPS, State, count, depth_bit, guest_flags};
use crate::scan::Scan;
use cranelift_codegen::ir::{
    BlockArg, InstBuilder, Value,
    condcodes::IntCC,
    types::{I64, I128},
};
use forthling::native::{Op, Primitive};

const ROW_GROUP: usize = 4;

impl Lower<'_, '_> {
    pub(super) fn checked_scan(
        &mut self,
        scan: &Scan,
        body: &[Op],
        exit: usize,
        mut state: State,
        [start, limit]: [Value; 2],
        skip_equal: bool,
    ) {
        if skip_equal {
            let active = self.builder.create_block();
            let after = self.block(exit);
            let equal = self.builder.ins().icmp(IntCC::Equal, start, limit);
            self.builder
                .ins()
                .brif(equal, after, &state.args(), active, &[]);
            self.builder.switch_to_block(active);
        }

        // Only handle an increasing, non-wrapping run of indices. As in the
        // general native loop, charge every projected op including LOOP.
        let iterations = self.builder.ins().isub(limit, start);
        let nonnegative = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, start, 0);
        let increasing = self.builder.ins().icmp(IntCC::SignedLessThan, start, limit);
        let cost = count(body.len() + 1);
        let bounded = self.builder.ins().icmp_imm_u(
            IntCC::UnsignedLessThanOrEqual,
            iterations,
            MAX_NATIVE_STEPS / cost,
        );
        let ordered = self.builder.ins().band(nonnegative, increasing);
        let finite = self.builder.ins().band(ordered, bounded);
        self.guard(finite);
        let charge = self.builder.ins().imul_imm_s(iterations, cost);
        let steps = self.builder.ins().iadd(state.steps, charge);
        let budget_ok =
            self.builder
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, steps, MAX_NATIVE_STEPS);

        // Prove base + index * stride + field is a valid cell offset for
        // every read, using division so the check itself cannot overflow.
        let base = scan.base.map_or_else(
            || self.builder.ins().iconst(I64, 0),
            |slot| state.stack[slot],
        );
        let base_ok = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, base, self.last_cell);
        let available = self.builder.ins().isub(self.last_cell, base);
        let field = i64::from(*scan.fields.last().expect("scan with a field"));
        let field_ok =
            self.builder
                .ins()
                .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, available, field);
        let safe_span = self.builder.ins().iadd_imm_s(available, -field);
        let max_index = self.builder.ins().udiv_imm_u(safe_span, scan.stride);
        let last_index = self.builder.ins().iadd_imm_s(limit, -1);
        let last_ok =
            self.builder
                .ins()
                .icmp(IntCC::UnsignedLessThanOrEqual, last_index, max_index);
        let first_ok = self.builder.ins().band(base_ok, field_ok);
        let span_ok = self.builder.ins().band(first_ok, last_ok);
        let allowed = self.builder.ins().band(budget_ok, span_ok);
        self.guard(allowed);

        let scan_loop = self.builder.create_block();
        for _ in 0..2 + state.stack.len() {
            self.builder.append_block_param(scan_loop, I64);
        }
        let start_offset = self.builder.ins().imul_imm_s(start, scan.stride);
        let start_offset = self.builder.ins().iadd(base, start_offset);
        let pointer = self.builder.ins().iadd(self.memory, start_offset);
        let finished = self.builder.create_block();
        for _ in &state.stack {
            self.builder.append_block_param(finished, I64);
        }
        if let Some(accumulator) = scan.accumulator
            && let Some(offsets) = group_offsets(scan)
        {
            let [index, pointer] = self.scan_groups(
                scan,
                body,
                &mut state,
                [start, pointer, iterations],
                accumulator,
                &offsets,
            );
            let remainder = self
                .builder
                .ins()
                .band_imm_s(iterations, count(ROW_GROUP - 1));
            let complete = self.builder.ins().icmp_imm_s(IntCC::Equal, remainder, 0);
            self.builder.ins().brif(
                complete,
                finished,
                &cells_as_block_args(&state.stack),
                scan_loop,
                &scan_args(index, pointer, &state.stack),
            );
        } else {
            self.builder
                .ins()
                .jump(scan_loop, &scan_args(start, pointer, &state.stack));
        }
        self.builder.switch_to_block(scan_loop);

        let (&[index, pointer], stack) = self
            .builder
            .block_params(scan_loop)
            .split_first_chunk::<2>()
            .expect("index and pointer block parameters");
        state.stack = stack.to_vec();
        let fields = self.scan_fields(pointer, &scan.fields);
        self.scan_row(scan, body, &mut state, index, &fields);
        let next_index = self.builder.ins().iadd_imm_s(index, 1);
        let next_pointer = self.builder.ins().iadd_imm_s(pointer, scan.stride);
        let more = self.builder.ins().icmp(IntCC::NotEqual, next_index, limit);
        self.builder.ins().brif(
            more,
            scan_loop,
            &scan_args(next_index, next_pointer, &state.stack),
            finished,
            &cells_as_block_args(&state.stack),
        );
        self.builder.switch_to_block(finished);
        state.stack = self.builder.block_params(finished).to_vec();
        state.steps = steps;
        state.depths = self
            .builder
            .ins()
            .bor_imm_s(state.depths, depth_bit(scan.peak));
        self.jump(exit, &state);
    }

    fn scan_groups(
        &mut self,
        scan: &Scan,
        body: &[Op],
        state: &mut State,
        [start, pointer, iterations]: [Value; 3],
        accumulator: usize,
        offsets: &[i32],
    ) -> [Value; 2] {
        let rows = count(ROW_GROUP);
        let grouped = self.builder.ins().band_imm_s(iterations, -rows);
        let limit = self.builder.ins().iadd(start, grouped);
        let group = self.builder.create_block();
        let tail = self.builder.create_block();
        let merge = self.builder.create_block();
        for _ in 0..2 + ROW_GROUP {
            self.builder.append_block_param(group, I64);
        }
        for _ in 0..3 {
            self.builder.append_block_param(tail, I64);
        }
        let initial = state.stack[accumulator];
        let zero = self.builder.ins().iconst(I64, 0);
        let mut sums = [zero; ROW_GROUP];
        sums[0] = initial;
        let no_group = self.builder.ins().icmp_imm_s(IntCC::Equal, grouped, 0);
        self.builder.ins().brif(
            no_group,
            tail,
            &[start.into(), pointer.into(), initial.into()],
            group,
            &scan_args(start, pointer, &sums),
        );
        self.builder.switch_to_block(group);
        let (&[index, pointer], args) = self
            .builder
            .block_params(group)
            .split_first_chunk::<2>()
            .expect("index and pointer block parameters");
        sums.copy_from_slice(args);
        let invariant = state.stack.clone();
        let fields = self.scan_fields(pointer, offsets);
        for (lane, (sum, fields)) in sums
            .iter_mut()
            .zip(fields.chunks_exact(scan.fields.len()))
            .enumerate()
        {
            let index = self.builder.ins().iadd_imm_s(index, count(lane));
            state.stack.clone_from(&invariant);
            state.stack[accumulator] = *sum;
            self.scan_row(scan, body, state, index, fields);
            *sum = state.stack[accumulator];
        }
        let next_index = self.builder.ins().iadd_imm_s(index, rows);
        let next_pointer = self.builder.ins().iadd_imm_s(pointer, rows * scan.stride);
        let more = self.builder.ins().icmp(IntCC::NotEqual, next_index, limit);
        self.builder.ins().brif(
            more,
            group,
            &scan_args(next_index, next_pointer, &sums),
            merge,
            &[],
        );
        self.builder.switch_to_block(merge);
        let [a, b, c, d] = sums;
        let ab = self.builder.ins().iadd(a, b);
        let cd = self.builder.ins().iadd(c, d);
        let sum = self.builder.ins().iadd(ab, cd);
        self.builder
            .ins()
            .jump(tail, &[next_index.into(), next_pointer.into(), sum.into()]);
        self.builder.switch_to_block(tail);
        let [index, pointer, sum] = self
            .builder
            .block_params(tail)
            .try_into()
            .expect("scan tail inputs");
        state.stack = invariant;
        state.stack[accumulator] = sum;
        [index, pointer]
    }

    fn scan_row(
        &mut self,
        scan: &Scan,
        body: &[Op],
        state: &mut State,
        index: Value,
        fields: &[Value],
    ) {
        let mut fetches = scan.fetch_slots.iter();
        for &op in body {
            match op {
                Op::Tick => {}
                Op::Literal(value) => state.stack.push(self.builder.ins().iconst(I64, value)),
                Op::Prim(Primitive::Index) => state.stack.push(index),
                Op::Prim(Primitive::Fetch) => {
                    state.pop();
                    state
                        .stack
                        .push(fields[*fetches.next().expect("proved row read")]);
                }
                Op::Prim(primitive) => self.primitive(primitive, state),
                _ => unreachable!("proved straight-line scan"),
            }
        }
    }

    fn scan_fields(&mut self, pointer: Value, offsets: &[i32]) -> Vec<Value> {
        let mut fields = Vec::with_capacity(offsets.len());
        let mut remaining = offsets.iter().copied().peekable();
        while let Some(offset) = remaining.next() {
            if let Some(next) = offset.checked_add(8)
                && remaining.peek() == Some(&next)
            {
                // Both adjacent cells were independently proved in range.
                let pair = self
                    .builder
                    .ins()
                    .load(I128, guest_flags(), pointer, offset);
                let (low, high) = self.builder.ins().isplit(pair);
                fields.extend([low, high]);
                remaining.next();
            } else {
                fields.push(self.builder.ins().load(I64, guest_flags(), pointer, offset));
            }
        }
        fields
    }
}

fn group_offsets(scan: &Scan) -> Option<Vec<i32>> {
    scan.stride.checked_mul(count(ROW_GROUP))?;
    let mut offsets = Vec::with_capacity(ROW_GROUP * scan.fields.len());
    for lane in 0..ROW_GROUP {
        let row = scan.stride * count(lane);
        for &field in &scan.fields {
            offsets.push(i32::try_from(row.checked_add(i64::from(field))?).ok()?);
        }
    }
    Some(offsets)
}

fn scan_args(index: Value, pointer: Value, stack: &[Value]) -> Vec<BlockArg> {
    [index, pointer]
        .into_iter()
        .chain(stack.iter().copied())
        .map(BlockArg::from)
        .collect()
}

fn cells_as_block_args(stack: &[Value]) -> Vec<BlockArg> {
    stack.iter().copied().map(BlockArg::from).collect()
}
