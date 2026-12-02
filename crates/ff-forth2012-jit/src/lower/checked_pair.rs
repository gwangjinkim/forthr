use super::{Lower, MAX_NATIVE_STEPS, State, count, depth_bit, guest_flags};
use crate::interval::Pair;
use cranelift_codegen::ir::{BlockArg, InstBuilder, Value, condcodes::IntCC, types::I64};
use forthling::native::Op;

const SEARCH_LANES: usize = 8;

impl Lower<'_, '_> {
    pub(super) fn checked_pair(
        &mut self,
        pair: Pair,
        suffix: &[Op],
        exit: usize,
        mut state: State,
        [start, limit]: [Value; 2],
        (width, skip_equal): (usize, bool),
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
        let nonnegative = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, start, 0);
        let increasing = self.builder.ins().icmp(IntCC::SignedLessThan, start, limit);
        let matches_width =
            self.builder
                .ins()
                .icmp_imm_s(IntCC::Equal, state.stack[pair.width_slot], count(width));
        let admissible = self.builder.ins().band(nonnegative, increasing);
        let admissible = self.builder.ins().band(admissible, matches_width);
        self.guard(admissible);

        let interval = pair.interval;
        let fixed = count(pair.fixed_steps + interval.header_steps);
        let common = count(interval.header_steps + interval.false_steps);
        let delta = count(interval.true_steps) - count(interval.false_steps);
        let max_probes = i64::from((width + 1).ilog2()) + 1;
        let worst = fixed + max_probes * (common + delta.max(0));
        let iterations = self.builder.ins().isub(limit, start);
        let bounded = self.builder.ins().icmp_imm_u(
            IntCC::UnsignedLessThanOrEqual,
            iterations,
            MAX_NATIVE_STEPS / worst,
        );
        let charges = self.builder.ins().imul_imm_s(iterations, worst);
        let total = self.builder.ins().iadd(state.steps, charges);
        let budget =
            self.builder
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, total, MAX_NATIVE_STEPS);
        let allowed = self.builder.ins().band(bounded, budget);
        self.guard(allowed);

        let width_value = self.builder.ins().iconst(I64, count(width));
        let table = self.pair_span(
            state.cached[interval.base_slot],
            width_value,
            pair.key_address,
        );
        let queries = self.pair_span(state.cached[pair.query_slot], limit, pair.key_address);
        let address = self.rank_table(width);

        let batch = self.builder.create_block();
        let finished = self.builder.create_block();
        for _ in 0..2 + state.stack.len() {
            self.builder.append_block_param(batch, I64);
        }
        self.builder.ins().jump(batch, &pair_args(start, &state));
        self.builder.switch_to_block(batch);
        let (&[index, steps], stack) = self
            .builder
            .block_params(batch)
            .split_first_chunk::<2>()
            .expect("paired loop parameters");
        state.stack = stack.to_vec();
        state.steps = steps;
        let last = self.builder.ins().iadd_imm_s(limit, -1);
        let lanes: [(Value, Option<Value>); SEARCH_LANES] = std::array::from_fn(|lane| {
            if lane == 0 {
                return (index, None);
            }
            let candidate = self.builder.ins().iadd_imm_s(index, count(lane));
            let active = self
                .builder
                .ins()
                .icmp(IntCC::UnsignedLessThan, candidate, limit);
            // Unused lanes read the last valid query and contribute no effects.
            let clamped = self.builder.ins().select(active, candidate, last);
            (clamped, Some(active))
        });
        let keys = lanes.map(|(index, _)| {
            let offset = self.builder.ins().ishl_imm_s(index, 3);
            let pointer = self.builder.ins().iadd(queries, offset);
            self.builder.ins().load(I64, guest_flags(), pointer, 0)
        });
        let ranks = self.rank_probes(table, keys, width, address);
        let zero = self.builder.ins().iconst(I64, 0);
        let mut cost = zero;

        // Run the pure suffix in guest order, selecting the last active
        // result separately from the loop-carried suffix calculations.
        let mut committed = state.stack.clone();
        for ((index, active), [rank, probes, right]) in lanes.into_iter().zip(ranks) {
            let common_steps = self.builder.ins().imul_imm_s(probes, common);
            let extra = self.builder.ins().imul_imm_s(right, delta);
            let steps = self.builder.ins().iadd(common_steps, extra);
            let steps = self.builder.ins().iadd_imm_s(steps, fixed);
            let steps = active.map_or(steps, |active| {
                self.builder.ins().select(active, steps, zero)
            });
            cost = self.builder.ins().iadd(cost, steps);
            state.loops.push((index, limit));
            state.stack.extend([rank, rank]);
            for &op in suffix {
                match op {
                    Op::Tick => {}
                    Op::Literal(value) => state.stack.push(self.builder.ins().iconst(I64, value)),
                    Op::Prim(primitive) => self.primitive(primitive, &mut state),
                    _ => unreachable!("proved pure search suffix"),
                }
            }
            state.loops.pop();
            if let Some(active) = active {
                for (previous, result) in committed.iter_mut().zip(state.stack.iter().copied()) {
                    if *previous != result {
                        *previous = self.builder.ins().select(active, result, *previous);
                    }
                }
            } else {
                committed.clone_from(&state.stack);
            }
        }
        state.stack = committed;
        state.steps = self.builder.ins().iadd(state.steps, cost);
        let index = self.builder.ins().iadd_imm_s(lanes[SEARCH_LANES - 1].0, 1);
        let more = self.builder.ins().icmp(IntCC::NotEqual, index, limit);
        self.builder
            .ins()
            .brif(more, batch, &pair_args(index, &state), finished, &[]);
        self.builder.switch_to_block(finished);
        // As neither read span can overlap the key cell, only the last
        // logical write is observable. All spare lanes have that same key.
        let last_key = keys[SEARCH_LANES - 1];
        state.cached[pair.key_slot] = last_key;
        self.builder.ins().store(
            guest_flags(),
            last_key,
            self.cached_pointers[pair.key_slot],
            0,
        );
        state.depths = self
            .builder
            .ins()
            .bor_imm_s(state.depths, depth_bit(pair.peak));
        self.jump(exit, &state);
    }

    fn pair_span(&mut self, base: Value, limit: Value, key: usize) -> Value {
        let base_ok = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, base, self.last_cell);
        let available = self.builder.ins().isub(self.last_cell, base);
        let last_index = self.builder.ins().ushr_imm_s(available, 3);
        let last = self.builder.ins().iadd_imm_s(limit, -1);
        let in_span = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, last, last_index);
        let bytes = self.builder.ins().ishl_imm_s(limit, 3);
        let end = self.builder.ins().iadd(base, bytes);
        let before_key =
            self.builder
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, end, count(key));
        let after_key = self.builder.ins().icmp_imm_u(
            IntCC::UnsignedGreaterThanOrEqual,
            base,
            count(key).wrapping_add(8),
        );
        let disjoint = self.builder.ins().bor(before_key, after_key);
        let valid = self.builder.ins().band(base_ok, in_span);
        let allowed = self.builder.ins().band(valid, disjoint);
        self.guard(allowed);
        self.builder.ins().iadd(self.memory, base)
    }
}

fn pair_args(index: Value, state: &State) -> Vec<BlockArg> {
    [index, state.steps]
        .into_iter()
        .chain(state.stack.iter().copied())
        .map(Into::into)
        .collect()
}
