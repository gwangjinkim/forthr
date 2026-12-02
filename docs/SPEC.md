# Typed Forth language

The normative v0.1 grammar and semantic rules are in sections 4 and 5 of [the implementation plan](../IMPLEMENTATION_PLAN.md). The reference engine implements the checked subset in [the compatibility table](COMPATIBILITY.md).

The dialect uses case-sensitive ASCII words, signed 64-bit cells and a separate Boolean type. The top of each displayed stack is on the right. ASCII whitespace separates ordinary tokens. The characters `:`, `;`, `(`, `)` and `\` are recognized even when adjacent to a word. `\` starts a line comment, and parenthesized comments allow UTF-8 and end at the first closing parenthesis. The parenthesized group after a definition name is its checked stack signature. A word name may contain up to 128 ASCII bytes and each signature up to 256 types.

```forth
: square ( i64 -- i64 ) dup * ;
: sumsq ( i64 i64 -- i64 ) square swap square + ;
3 4 sumsq
```

Calls bind to the word version present at the call's source position. Each definition can access only its declared input suffix. All control-flow joins compare complete stack shapes. When a loop predicate changes stack shape, its false path keeps that new shape and its true path must restore the header shape at `repeat`.

The library exposes byte spans and can derive a line and column from the exact UTF-8 source. A top-level span refers to the complete submission. A runtime span inside a word is relative to that saved definition. Its version and source ID allow a host to retrieve the related source.

A submission is checked before atomic publication. Runtime effects commit one operation at a time. A runtime error discards the invocation stack and keeps published definitions, previous output and previous buffer effects. A portable snapshot stores the full ordered dictionary version graph separately from its latest-name mapping. Restore uses a fresh session and rechecks every definition and dependency. Live stacks, handles and host-bound dictionaries are outside the snapshot format.
