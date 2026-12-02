# Language fuel version 1

Each canonical executable operation costs one unit, including return and control terminators. Reserve the entire block at entry, before any logical stack or operation checks. An unaffordable reservation spends nothing. A subsequent error leaves the reservation spent. The straight-line program `2 3 +` costs four units.

Block barriers surround division, remainder, output, user calls and explicit dynamic effects. Literals, shuffles, comparisons, wrapping arithmetic and Boolean operations remain in their surrounding straight-line block. An invocation starts with one logical call frame. Operation-level logical growth, dynamic operand validation, capabilities, dynamic fuel, object/output quotas and effects are checked in that order when applicable. See [the plan](../IMPLEMENTATION_PLAN.md) sections 5.5–5.8.

A call or effect is a single-operation block. The next operation begins a new block. An `if` condition ends its current block with a conditional branch. An explicit `else` adds a jump at the end of the true arm. Both arms enter charged blocks as needed, and the join starts a block. A loop starts a block at its header. The predicate and branch end the predicate path, and `repeat` adds a charged jump back. A named word and top-level source each have an explicit `Return`.

`buf.new` validates a nonnegative length and checked size arithmetic, then reserves one additional unit per element before checking heap quotas or allocating. The other buffer operations use the single-operation block cost. Host calls have a base reservation followed by their registered dynamic cost after validation and permission checks. Failed dynamic reservations leave the remaining budget unchanged. Failed quota checks after a successful reservation keep that reservation spent.

Trace events record the attempted operation, its block reservation (zero for continuation steps), pre-operation fuel and logical depths. Tracing stops retaining events at its configured cap and reports truncation. Runtime locations inside a named word are byte offsets into its retained definition source. Top-level locations are offsets into the submission.
