# 0015 — Build the verified reference core

Accepted 2026-12-01. One focused implementation-session comparison, with independent source review. The four original references remain design or external-oracle inputs. Forthling and Ferth remain external baselines.

| Contract | Forthling restricted frontend | Ferth adapter | New core |
| --- | --- | --- | --- |
| Static signatures and joins | Add a checker and bypass dynamic entry points | Add a checker and restrict native-width instruction entry | Check typed operations before issuing code |
| Immutable word versions and atomic publication | Ordinary calls already bind execution tokens. Freeze mutation and replace submission publication | Separate dictionary/code ownership from writable data space | Publish a checked overlay and retain resolved versions |
| Opaque objects and host effects | Use checked wrappers and remove raw guest addresses from the profile | Replace conventional data-space access in the verified profile | Own handles and typed operations directly |
| Canonical fuel and error order | Replace or instrument dispatch for block reservations | Replace or instrument threaded dispatch | Execute reserved canonical blocks |
| Partial checker state | Produce from a separate typed frontend | Produce from a separate typed frontend | Retain bounded summaries from the checker |

A frontend over Forthling could typecheck the permitted vocabulary and emit ordinary Forth. It would still need to mediate every effect and execution entry, preserve source spans and resolve failure ordering. Implementing the metering and publication boundaries there is estimated to require overlapping VM and compiler work. The fresh core uses a checked dictionary overlay, explicit frames and block reservations with no transplanted implementation. Falsify this choice if a small restricted adapter can pass the same type, publication, object and fuel tests while leaving upstream dispatch and host memory unchanged.

Internal crate names are `ff-core` and `ff-cli` and the executable is `forth`. The public brand stays open. Original code uses the plan's provisional MIT or Apache-2.0 choice. No upstream source was reused.
