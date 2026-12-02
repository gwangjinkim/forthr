use super::{Lower, MAX_NATIVE_STEPS, State, count, depth_bit, guest_flags};
use crate::interval::{Interval, Key, MAX_COST_RANKS, rank_costs};
use cranelift_codegen::ir::{
    Block, BlockArg, InstBuilder, MemFlagsData, Value, ValueDef, condcodes::IntCC, types::I64,
};
use cranelift_frontend::FunctionBuilder;

impl Lower<'_, '_> {
    pub(super) fn checked_interval(&mut self, interval: Interval, mut state: State) {
        let locate = self.builder.create_block();
        let mut skipped = state.clone();
        skipped.steps = self
            .builder
            .ins()
            .iadd_imm_s(state.steps, count(interval.header_steps));
        skipped.depths = self
            .builder
            .ins()
            .bor_imm_s(state.depths, depth_bit(interval.header_peak));
        let low = state.stack[interval.low_slot];
        let high = state.stack[interval.high_slot];
        let cost_width = if self.probe_costs.is_none() {
            width_hint(self.builder, low, high)
        } else {
            None
        };
        let nonempty = self.builder.ins().icmp(IntCC::SignedLessThan, low, high);
        let exit = self.block(interval.exit);
        self.builder
            .ins()
            .brif(nonempty, locate, &[], exit, &skipped.args());

        self.builder.switch_to_block(locate);
        let base = state.cached[interval.base_slot];
        let base_ok = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, base, self.last_cell);
        let available = self.builder.ins().isub(self.last_cell, base);
        let last_index = self.builder.ins().ushr_imm_s(available, 3);
        let highest = self.builder.ins().iadd_imm_s(high, -1);
        let high_ok = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, highest, last_index);
        let low_ok = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, low, 0);
        let budget_ok = self.builder.ins().icmp_imm_u(
            IntCC::UnsignedLessThanOrEqual,
            state.steps,
            MAX_NATIVE_STEPS - count(interval.max_steps),
        );
        let address_ok = self.builder.ins().band(base_ok, high_ok);
        let search_ok = self.builder.ins().band(low_ok, budget_ok);
        let allowed = self.builder.ins().band(address_ok, search_ok);
        self.guard(allowed);

        let host_base = self.builder.ins().iadd(self.memory, base);
        let key = match interval.key {
            Key::Cached(slot) => state.cached[slot],
            Key::Input(slot) => state.stack[slot],
            Key::Literal(value) => self.builder.ins().iconst(I64, value),
        };
        let width = self.builder.ins().isub(high, low);
        let prior = self.builder.ins().iadd_imm_s(width, -1);
        let remaining_bits = self.builder.ins().band(width, prior);
        let power_of_two = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, remaining_bits, 0);
        let perfect = self.builder.create_block();
        let general = self.builder.create_block();
        let finished = self.builder.create_block();
        for _ in 0..3 {
            self.builder.append_block_param(finished, I64);
        }
        self.builder
            .ins()
            .brif(power_of_two, perfect, &[], general, &[]);
        self.builder.switch_to_block(perfect);
        self.power_of_two_probes(width, low, host_base, key, finished);
        self.builder.switch_to_block(general);
        if let Some(cost_width) = cost_width {
            let address = self.rank_table(cost_width);
            let direct = self.builder.create_block();
            let counted = self.builder.create_block();
            let matches = self
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, width, count(cost_width));
            self.builder.ins().brif(matches, direct, &[], counted, &[]);
            self.builder.switch_to_block(direct);
            let offset = self.builder.ins().ishl_imm_s(low, 3);
            let pointer = self.builder.ins().iadd(host_base, offset);
            let [[rank, probes, right]] = self.rank_probes(pointer, [key], cost_width, address);
            let result = self.builder.ins().iadd(low, rank);
            self.builder
                .ins()
                .jump(finished, &[result.into(), probes.into(), right.into()]);
            self.builder.switch_to_block(counted);
        }
        self.counted_probes(low, high, host_base, key, finished);

        self.builder.switch_to_block(finished);
        let [result, probes, true_probes] = self
            .builder
            .block_params(finished)
            .try_into()
            .expect("interval result ABI");
        let common = count(interval.header_steps + interval.false_steps);
        let true_delta = count(interval.true_steps) - count(interval.false_steps);
        let shared_cost = self.builder.ins().imul_imm_s(probes, common);
        let extra_true_cost = self.builder.ins().imul_imm_s(true_probes, true_delta);
        let extra = self.builder.ins().iadd(shared_cost, extra_true_cost);
        state.steps = self.builder.ins().iadd(skipped.steps, extra);
        state.depths = if interval.true_peak == interval.false_peak {
            self.builder
                .ins()
                .bor_imm_s(skipped.depths, depth_bit(interval.true_peak))
        } else {
            let false_probes = self.builder.ins().isub(probes, true_probes);
            let depths = self.counted_depth(skipped.depths, true_probes, interval.true_peak);
            self.counted_depth(depths, false_probes, interval.false_peak)
        };
        state.stack[interval.low_slot] = result;
        state.stack[interval.high_slot] = result;
        self.jump(interval.exit, &state);
    }

    fn power_of_two_probes(
        &mut self,
        width: Value,
        low: Value,
        base: Value,
        key: Value,
        done: Block,
    ) {
        let probe = self.builder.create_block();
        self.builder.append_block_param(probe, I64);
        self.builder.append_block_param(probe, I64);
        let extra = self.builder.create_block();
        let summarize = self.builder.create_block();
        let first_stride = self.builder.ins().ushr_imm_s(width, 1);
        let no_stride = self.builder.ins().icmp_imm_s(IntCC::Equal, first_stride, 0);
        self.builder.ins().brif(
            no_stride,
            extra,
            &[],
            probe,
            &[low.into(), first_stride.into()],
        );

        self.builder.switch_to_block(probe);
        let [cursor, stride] = self
            .builder
            .block_params(probe)
            .try_into()
            .expect("stride probe ABI");
        // Before the first right move, cursor is the original low endpoint.
        // After a right move it is one less than the new low endpoint. Both
        // cases probe cursor + stride. Each right choice sets one offset bit.
        let mid = self.builder.ins().iadd(cursor, stride);
        let advance = self.probe_is_less(base, mid, key);
        let cursor = self.builder.ins().select(advance, mid, cursor);
        let next_stride = self.builder.ins().ushr_imm_s(stride, 1);
        let more = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::NotEqual, next_stride, 0);
        self.builder.ins().brif(
            more,
            probe,
            &[cursor.into(), next_stride.into()],
            summarize,
            &[],
        );

        self.builder.switch_to_block(summarize);
        let decisions = self.builder.ins().isub(cursor, low);
        let all_left = self.builder.ins().icmp_imm_s(IntCC::Equal, decisions, 0);
        let result = self.builder.ins().iadd_imm_s(cursor, 1);
        let probes = self.builder.ins().ctz(width);
        let taken = self.builder.ins().popcnt(decisions);
        self.builder.ins().brif(
            all_left,
            extra,
            &[],
            done,
            &[result.into(), probes.into(), taken.into()],
        );

        self.builder.switch_to_block(extra);
        // The only leaf pair requiring another comparison is at the far
        // left. This also handles the width-one tree with no stride probes.
        let advance = self.probe_is_less(base, low, key);
        let taken = self.builder.ins().uextend(I64, advance);
        let result = self.builder.ins().iadd(low, taken);
        let probes = self.builder.ins().ctz(width);
        let probes = self.builder.ins().iadd_imm_s(probes, 1);
        self.builder
            .ins()
            .jump(done, &[result.into(), probes.into(), taken.into()]);
    }

    fn counted_probes(&mut self, low: Value, high: Value, base: Value, key: Value, done: Block) {
        let probe = self.builder.create_block();
        for _ in 0..3 {
            self.builder.append_block_param(probe, I64);
        }
        let finished = self.builder.create_block();
        self.builder.append_block_param(finished, I64);
        self.builder.append_block_param(finished, I64);

        // A separate first probe allows a known initial interval to fold its
        // midpoint and first pair of candidate bounds into constants.
        let (first_low, first_high, first_right) = self.probe_step(low, high, base, key);
        let counts = self.select_const(first_right, 65, 1);
        let more = self
            .builder
            .ins()
            .icmp(IntCC::SignedLessThan, first_low, first_high);
        self.builder.ins().brif(
            more,
            probe,
            &[first_low.into(), first_high.into(), counts.into()],
            finished,
            &[first_low.into(), counts.into()],
        );

        self.builder.switch_to_block(probe);
        let [low, high, counts] = self
            .builder
            .block_params(probe)
            .try_into()
            .expect("interval probe ABI");
        let (low, high, advance) = self.probe_step(low, high, base, key);
        // Each count fits six bits. Keep both in one loop-carried cell and
        // apply the original arm costs only when the interval closes.
        let increment = self.select_const(advance, 65, 1);
        let counts = self.builder.ins().iadd(counts, increment);
        let more = self.builder.ins().icmp(IntCC::SignedLessThan, low, high);
        self.builder.ins().brif(
            more,
            probe,
            &[low.into(), high.into(), counts.into()],
            finished,
            &[low.into(), counts.into()],
        );

        self.builder.switch_to_block(finished);
        let [low, counts] = self
            .builder
            .block_params(finished)
            .try_into()
            .expect("interval result ABI");
        let probes = self.builder.ins().band_imm_s(counts, 63);
        let true_probes = self.builder.ins().ushr_imm_s(counts, 6);
        self.builder
            .ins()
            .jump(done, &[low.into(), probes.into(), true_probes.into()]);
    }

    pub(super) fn rank_table(&mut self, width: usize) -> i64 {
        let costs = rank_costs(width);
        let address = costs.as_ptr().expose_provenance() as i64;
        self.probe_costs = Some(costs);
        address
    }

    pub(super) fn rank_probes<const N: usize>(
        &mut self,
        start_pointer: Value,
        keys: [Value; N],
        width: usize,
        address: i64,
    ) -> [[Value; 3]; N] {
        if N >= 8 {
            return self.rolled_rank_probes(start_pointer, keys, width, address);
        }
        let mut leaves = width + 1;
        let base_depth = leaves.ilog2();
        let zero = self.builder.ins().iconst(I64, 0);
        let cell = self.builder.ins().iconst(I64, 8);
        let mut cursors = [start_pointer; N];
        let mut surpluses = [zero; N];
        let mut next_record = None;
        // Each level has either floor(initial_leaves / 2^level) terminal
        // ranks or one more. Surplus is the extra rank in bytes. When the
        // minimum leaf count is even, only the left child gets the surplus.
        // When it is odd, the left child always gets one extra rank. The
        // cursor includes the surplus at even counts, making the pivot a
        // fixed byte displacement in either case.
        for _ in 0..base_depth {
            let even = leaves.is_multiple_of(2);
            leaves /= 2;
            let next_even = leaves.is_multiple_of(2);
            let half_bytes = (leaves as i32) * 8;
            let pivot_bytes = if even { half_bytes - 8 } else { half_bytes };
            // Issue the independent loads before either comparison.
            let records: [Value; N] = std::array::from_fn(|lane| {
                next_record
                    .take()
                    .unwrap_or_else(|| self.load_probe(cursors[lane], pivot_bytes))
            });
            for lane in 0..N {
                let (cursor, surplus) = (cursors[lane], surpluses[lane]);
                let mut right = self
                    .builder
                    .ins()
                    .iadd_imm_s(cursor, i64::from(pivot_bytes) + 8);
                let mut left = cursor;
                let (right_extra, left_extra) = if even {
                    if !next_even {
                        left = self.builder.ins().isub(cursor, surplus);
                    }
                    (zero, surplus)
                } else {
                    if next_even {
                        right = self.builder.ins().iadd(right, surplus);
                        left = self.builder.ins().iadd_imm_s(cursor, 8);
                    }
                    (surplus, cell)
                };
                let advance =
                    self.builder
                        .ins()
                        .icmp(IntCC::SignedLessThan, records[lane], keys[lane]);
                if N == 1
                    && width >= 16 * 1024
                    && ((32..64).contains(&leaves) || (128..256).contains(&leaves))
                {
                    // A scalar search can instead overlap a probe with
                    // speculative loads of both children, proved in span.
                    let offset = (leaves / 2) as i32 * 8 - if next_even { 8 } else { 0 };
                    let left_record = self.load_probe(left, offset);
                    let right_record = self.load_probe(right, offset);
                    next_record = Some(self.builder.ins().select(
                        advance,
                        right_record,
                        left_record,
                    ));
                }
                (cursors[lane], surpluses[lane]) =
                    self.choose_bounds(advance, (right, right_extra), (left, left_extra));
            }
        }
        std::array::from_fn(|lane| {
            self.rank_cost(
                start_pointer,
                (cursors[lane], surpluses[lane], keys[lane]),
                width,
                (address, base_depth),
            )
        })
    }

    fn rolled_rank_probes<const N: usize>(
        &mut self,
        start_pointer: Value,
        keys: [Value; N],
        width: usize,
        address: i64,
    ) -> [[Value; 3]; N] {
        // Every rank takes this many probes, with at most one more.
        // Share the same emitted probe body across levels for wide groups.
        let depth = (width + 1).ilog2();
        let probe = self.builder.create_block();
        let finish = self.builder.create_block();
        for _ in 0..1 + N * 2 {
            self.builder.append_block_param(probe, I64);
        }
        let zero = self.builder.ins().iconst(I64, 0);
        let high = self.builder.ins().iconst(I64, count(width));
        let rounds = self.builder.ins().iconst(I64, i64::from(depth));
        let mut entry = vec![BlockArg::Value(rounds)];
        for _ in 0..N {
            entry.extend([BlockArg::Value(zero), BlockArg::Value(high)]);
        }
        self.builder.ins().jump(probe, &entry);
        self.builder.switch_to_block(probe);
        let params = self.builder.block_params(probe);
        let rounds = params[0];
        let bounds: [(Value, Value); N] =
            std::array::from_fn(|lane| (params[1 + lane * 2], params[2 + lane * 2]));
        let narrowed: [(Value, Value); N] = std::array::from_fn(|lane| {
            let (low, high) = bounds[lane];
            let (low, high, _) = self.probe_step(low, high, start_pointer, keys[lane]);
            (low, high)
        });
        let rounds = self.builder.ins().iadd_imm_s(rounds, -1);
        let more = self.builder.ins().icmp_imm_s(IntCC::NotEqual, rounds, 0);
        let mut next = vec![BlockArg::Value(rounds)];
        for (low, high) in narrowed {
            next.extend([BlockArg::Value(low), BlockArg::Value(high)]);
        }
        self.builder.ins().brif(more, probe, &next, finish, &[]);
        self.builder.switch_to_block(finish);
        std::array::from_fn(|lane| {
            let (low, high) = narrowed[lane];
            let offset = self.builder.ins().ishl_imm_s(low, 3);
            let cursor = self.builder.ins().iadd(start_pointer, offset);
            let surplus = self.builder.ins().isub(high, low);
            self.rank_cost(
                start_pointer,
                (cursor, surplus, keys[lane]),
                width,
                (address, depth),
            )
        })
    }

    fn rank_cost(
        &mut self,
        start_pointer: Value,
        (cursor, surplus, key): (Value, Value, Value),
        width: usize,
        (address, base_depth): (i64, u32),
    ) -> [Value; 3] {
        // With minimum leaf count one, the cursor points to low. It may
        // be one past the span when no last load is needed.
        let distance = self.builder.ins().isub(cursor, start_pointer);
        let mut rank = self.builder.ins().ushr_imm_s(distance, 3);
        if !(width + 1).is_power_of_two() {
            let extra = self.builder.create_block();
            let finished = self.builder.create_block();
            self.builder.append_block_param(finished, I64);
            let more = self.builder.ins().icmp_imm_s(IntCC::NotEqual, surplus, 0);
            self.builder
                .ins()
                .brif(more, extra, &[], finished, &[rank.into()]);

            self.builder.switch_to_block(extra);
            // A remaining interval contains just one pivot, at low.
            let advance = self.probe_at(cursor, 0, key);
            let taken = self.builder.ins().uextend(I64, advance);
            let next_rank = self.builder.ins().iadd(rank, taken);
            self.builder.ins().jump(finished, &[next_rank.into()]);
            self.builder.switch_to_block(finished);
            rank = self.builder.block_params(finished)[0];
        }
        // The width guard and narrowing proof bound the rank by the owned
        // table length. The immutable table lives as long as the region.
        let address = self.builder.ins().iadd_imm_s(rank, address);
        let cost =
            self.builder
                .ins()
                .uload8(I64, MemFlagsData::trusted().with_readonly(), address, 0);
        let extra_probe = self.builder.ins().band_imm_s(cost, 1);
        let probes = self
            .builder
            .ins()
            .iadd_imm_s(extra_probe, i64::from(base_depth));
        let right = self.builder.ins().ushr_imm_s(cost, 1);
        [rank, probes, right]
    }

    fn probe_step(
        &mut self,
        low: Value,
        high: Value,
        base: Value,
        key: Value,
    ) -> (Value, Value, Value) {
        let mid = self.midpoint(low, high);
        let advance = self.probe_is_less(base, mid, key);
        let after_mid = self.builder.ins().iadd_imm_s(mid, 1);
        let (low, high) = self.choose_bounds(advance, (after_mid, high), (low, mid));
        (low, high, advance)
    }

    fn midpoint(&mut self, low: Value, high: Value) -> Value {
        // Both endpoints are nonnegative signed cells. Their sum fits an
        // unsigned cell, so this equals lo + ((hi - lo) unsigned>> 1).
        let sum = self.builder.ins().iadd(high, low);
        self.builder.ins().ushr_imm_s(sum, 1)
    }

    fn choose_bounds(
        &mut self,
        advance: Value,
        right: (Value, Value),
        left: (Value, Value),
    ) -> (Value, Value) {
        if right.1 == left.1 {
            let first = self.builder.ins().select(advance, right.0, left.0);
            return (first, right.1);
        }
        // Use one paired select so the host can share comparison flags.
        let right = self.builder.ins().iconcat(right.0, right.1);
        let left = self.builder.ins().iconcat(left.0, left.1);
        let bounds = self.builder.ins().select(advance, right, left);
        self.builder.ins().isplit(bounds)
    }

    fn probe_is_less(&mut self, base: Value, index: Value, key: Value) -> Value {
        // A dominating range check proves every probed cell is in the slice.
        let offset = self.builder.ins().ishl_imm_s(index, 3);
        let pointer = self.builder.ins().iadd(base, offset);
        self.probe_at(pointer, 0, key)
    }

    fn probe_at(&mut self, pointer: Value, offset: i32, key: Value) -> Value {
        let record = self.load_probe(pointer, offset);
        self.builder.ins().icmp(IntCC::SignedLessThan, record, key)
    }

    fn load_probe(&mut self, pointer: Value, offset: i32) -> Value {
        self.builder.ins().load(I64, guest_flags(), pointer, offset)
    }

    fn counted_depth(&mut self, depths: Value, visits: Value, peak: usize) -> Value {
        let visited = self.builder.ins().icmp_imm_s(IntCC::NotEqual, visits, 0);
        let bit = self.select_const(visited, depth_bit(peak), 0);
        self.builder.ins().bor(depths, bit)
    }
}

fn width_hint(builder: &FunctionBuilder<'_>, low: Value, high: Value) -> Option<usize> {
    let low = literal_hint(builder, low)?;
    let high = literal_hint(builder, high)?;
    let width = usize::try_from(high.checked_sub(low)?).ok()?;
    ((16..MAX_COST_RANKS).contains(&width) && !width.is_power_of_two()).then_some(width)
}

pub(super) fn literal_hint(builder: &FunctionBuilder<'_>, mut value: Value) -> Option<i64> {
    let function = &builder.func;
    let dfg = &function.dfg;
    // Follow already-emitted incoming edges to find a useful candidate.
    // This is only a hint. Generated code checks the width at runtime.
    for _ in 0..16 {
        if let Some(constant) = super::predicates::literal(builder, value) {
            return Some(constant);
        }
        let ValueDef::Param(block, index) = dfg.value_def(value) else {
            return None;
        };
        let edge = function
            .layout
            .blocks()
            .filter_map(|from| function.layout.last_inst(from))
            .flat_map(|inst| {
                dfg.insts[inst].branch_destination(&dfg.jump_tables, &dfg.exception_tables)
            })
            .find(|edge| edge.block(&dfg.value_lists) == block)?;
        let BlockArg::Value(candidate) = edge.args(&dfg.value_lists).nth(index)? else {
            return None;
        };
        value = candidate;
    }
    None
}
