//! Guarantee 16, One step at a time: answers in any order are taken; records commit in number
//! order and receipts follow their commits.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    missing_docs,
    unused_results
)]
#![allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::print_stdout
)]
#![allow(clippy::wildcard_enum_match_arm, clippy::let_underscore_must_use)]
#![allow(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity
)]

#[path = "../support/mod.rs"]
mod support;

use smriti_core::*;
use support::rng::Rng;
use support::setup::*;

// covers: REQ-ORDER-001
#[test]
fn answers_in_random_orders_commit_in_number_order_with_receipts_after_commits() {
    for seed in 0..20 {
        let mut rng = Rng::new(seed);
        let mut bench = Bench::new(&small_settings(1), &five_places());
        for n in 1..=6 {
            bench.step(Command::Accept(incoming(n)));
        }
        for _ in 0..3_000 {
            if bench.pending.is_empty() {
                break;
            }
            let index = rng.below(bench.pending.len() as u64) as usize;
            let wish = bench.pending[index].clone();
            match bench.good_answer(&wish) {
                Some(answer) => {
                    bench.answer(&wish, answer);
                }
                None => {
                    bench.pending.remove(index);
                }
            }
        }
        let mut last = 0;
        let mut stored = std::collections::BTreeSet::new();
        for event in &bench.events {
            match event {
                EventKind::Committed { number, facts, .. } => {
                    assert!(number.0 > last, "seed {seed}: records out of order");
                    last = number.0;
                    for fact in facts {
                        if let Fact::Stored { object, place, .. } = fact {
                            stored.insert((*object, *place));
                        }
                    }
                }
                EventKind::Receipt { object, place, .. } => {
                    assert!(
                        stored.contains(&(*object, *place)),
                        "seed {seed}: receipt before commit"
                    );
                }
                _ => {}
            }
        }
        assert_eq!(bench.index.objects.len(), 6, "seed {seed}");
    }
}

// Deliberate break: in crates/smriti-core/src/journal/chain.rs, a record takes the clock's
// number instead of the next: "let number = self.clock.next();" becomes
// "let number = self.clock;".
// Result recorded in docs/deliberate-breaks.md.
