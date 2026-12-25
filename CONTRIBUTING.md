# Contributing

Thanks for improving Symlab Smriti. Use Rust 1.85 or newer (edition 2024), with `clippy` and
`rustfmt`:

```sh
cargo xtask check
```

`cargo xtask check` runs everything, in this order, and stops at the first group that fails:

| Group | What it checks |
|---|---|
| format | `cargo fmt --all -- --check`, as `rustfmt.toml` says (100 columns) |
| clippy | `cargo clippy --workspace --all-targets -- -D warnings`: every warning is an error |
| tests | `cargo test --release --workspace`: unit tests, the guarantee files, the contract suites and the simulator |
| own source checks | file size, line width, module names, layers, recursion, deviations, requirement trace |

CI runs the same on Linux and Windows, then `cargo xtask same`, and `cargo deny check` for
licences and advisories. A rule counts only when a check enforces it; if you add a rule, add its
check to `xtask/`.

Two more tasks:

- `cargo xtask trace` prints which tests cover which requirement of
  [docs/requirements.md](docs/requirements.md).
- `cargo xtask same` runs the same-seed-same-bytes test of the simulator.

The simulator runs 100 seeds by default. `SMRITI_SEEDS=10000` runs more, `SMRITI_SEED=n` runs one
seed alone, and `SMRITI_TRACE=1` prints its steps.

## The code standard

The limits are about how easily a newcomer can read the code:

| Rule | Limit | Checked by |
|---|---|---|
| Function | 40 lines | clippy `too_many_lines` |
| File | 450 lines of code before its unit tests; blank and comment lines not counted | xtask, file size |
| Complexity | 8 | clippy `cognitive_complexity` |
| Nesting | 3 | clippy `excessive_nesting`, set to 5 (clippy counts the `impl` and the body) |
| Parameters | 4; more become a named struct | clippy `too_many_arguments` |
| Line width | 100 columns, in every Rust file | rustfmt and xtask, line width |
| Names | full words; no module called `utils`, `helpers`, `common` or `manager` | xtask, names |
| Recursion | none; a function never calls itself | xtask, recursion |
| Public items | documented | `missing_docs`, an error under `-D warnings` |

**No panics.** In library code `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`,
`unreachable!`, unchecked indexing, unchecked arithmetic, `as` conversions and floating-point
arithmetic are denied. Tests may use them.

**No `unsafe`.** Every crate denies it. `smriti-store` reaches the Linux system calls it needs
through `rustix`, so it has no `unsafe` of its own.

**Every result is used.** `unused_must_use` is an error, and `let _ =` on a `Result` is refused.

**Few dependencies.** `smriti-core` uses nothing outside `std`. Elsewhere each dependency needs a
reason (written beside it in `Cargo.toml`), a licence that fits MIT and a fixed version.

## Layers

Inside `smriti-core` the top-level folders of `src/` are layers, lowest first:

```text
base → encoding → model → ledger → journal → plan → archive
```

A file may use `crate::<layer>` only for its own layer or a lower one. `cargo xtask check`
enforces it and reports any file outside a layer folder (`lib.rs` excepted).

## Deviations

An exception to a rule is a numbered deviation in [docs/deviations.md](docs/deviations.md), with
its tag in the code. The check fails on an untagged `allow`, an unlisted tag or a stale entry.

## Tests as evidence

- A guarantee is written in [docs/guarantees.md](docs/guarantees.md) only when its attack file in
  `crates/smriti-core/tests/guarantees/` exists and passes, and each was broken once on purpose
  ([docs/deliberate-breaks.md](docs/deliberate-breaks.md)).
- Every requirement carries at least one test with its id in a `// covers:` comment.
- A place in `smriti-store` passes the whole contract suite (`smriti_store::contract`).
- Numbers in the README and the crates' READMEs are measured, with the machine named. Write
  nothing that was not measured or tested.

## Commits

- One author per commit. No co-author lines.
- Small steps, each one tested: `cargo xtask check` passes before every commit.
- Give every change in behaviour a test.
- Add user-visible changes to `CHANGELOG.md`.

## Release checklist

1. Update the workspace version, the `version` of every path dependency, and `CHANGELOG.md`.
2. Run `cargo xtask check`, `cargo xtask same` and the simulator with more seeds
   (`SMRITI_SEEDS=10000`).
3. Run `cargo package --list -p <crate>` for each crate and read the list.
4. Tag the release (`vX.Y.Z`). The release workflow checks again and publishes the crates to
   crates.io in dependency order (`CRATES` in `.github/workflows/release.yml`).
