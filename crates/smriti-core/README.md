# smriti-core

The decisions of the Smriti archive engine, as a pure state machine.

Give it commands (an offered object, answers to its wishes, a person's decisions, places coming and
going, each with its moment) and it gives back a step: numbered events, wishes for the world (write
a temporary file, flush, publish without replacing, read back and hash, hold, remove, append to the
journal, scan the index) and the next deadline. It has no clock, thread, input, output or
dependency, so the same commands always give the same steps. The journal's chain hash is passed in.

It never drops an accepted object silently, gives a receipt only after the whole safe-write recipe
and the journal commit, counts copies once per failure domain a person declared, removes a copy only
with approval and held, freshly checked witnesses elsewhere, and keeps its memory fixed at start.
Sixteen guarantees, each with an attack test that was broken once on purpose:
<https://fahara02.github.io/symlab-smriti/guarantees.html>.

## Use it

```toml
[dependencies]
smriti-core = "1"
```

The crate's own documentation starts with a runnable example: <https://docs.rs/smriti-core>.

## Part of Symlab Smriti

Smriti keeps files safe for decades across places that each fail. The places themselves are in
`smriti-store`, how files lie on them in `smriti-layout`. The whole story, the design and the
measured numbers: <https://github.com/fahara02/symlab-smriti>.

**Not certified; no claim of compliance with any standard.**

MIT licence.
