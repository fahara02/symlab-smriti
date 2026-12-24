//! Guarantee 11, Nothing throws: no command, answer, moment or byte string makes a step panic
//! or end in an internal fault; every failure is typed. This file sends random commands, random
//! answers to real and made-up wishes, random journal bytes and random moments, and feeds random
//! bytes to every decoder.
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

fn random_answer(rng: &mut Rng) -> WishAnswer {
    match rng.below(11) {
        0 => WishAnswer::Done,
        1 => WishAnswer::Published,
        2 => WishAnswer::AlreadyThere,
        3 => WishAnswer::Mismatch,
        4 => WishAnswer::Hashed(if rng.chance(500) {
            object(rng.below(4))
        } else {
            garbage(rng.next())
        }),
        5 => WishAnswer::NotFound,
        6 => WishAnswer::Held {
            duration: DurationMs(rng.next() % 2_000_000),
            holder_boot: rng.below(3),
        },
        7 => WishAnswer::Removed,
        8 => WishAnswer::Scanned {
            objects: (0..rng.below(5)).map(|_| object(rng.below(6))).collect(),
            end: rng.chance(500),
        },
        9 => WishAnswer::Fetched(None),
        _ => WishAnswer::Failed(WishFailure::Io),
    }
}

fn random_command(rng: &mut Rng, bench: &Bench) -> Command {
    match rng.below(9) {
        0 => Command::Accept(incoming(rng.below(6))),
        1..=3 => {
            let wish = if !bench.pending.is_empty() && rng.chance(800) {
                bench.pending[rng.below(bench.pending.len() as u64) as usize].id
            } else {
                WishId {
                    epoch: Epoch(rng.below(3) as u32),
                    number: rng.below(500),
                }
            };
            Command::Answer {
                wish,
                answer: random_answer(rng),
            }
        }
        4 => Command::Decide(match rng.below(6) {
            0 => Decision::ApproveRemoval {
                object: object(rng.below(6)),
                place: place(rng.below(6) as u8),
            },
            1 => Decision::Hold {
                object: object(rng.below(6)),
            },
            2 => Decision::Release {
                object: object(rng.below(6)),
            },
            3 => Decision::Link {
                object: object(rng.below(6)),
                derived_from: Some(object(rng.below(6))),
            },
            4 => Decision::Withdraw {
                object: object(rng.below(6)),
            },
            _ => Decision::Resume {
                writer: writer(rng.below(4) as u8),
            },
        }),
        5 => {
            let place = place(rng.below(7) as u8);
            if rng.chance(500) {
                Command::Place(PlaceChange::Attached {
                    place,
                    holder_boot: rng.below(3),
                })
            } else {
                Command::Place(PlaceChange::Away { place })
            }
        }
        6 => Command::DeclareDomain(DomainDeclaration {
            node: DomainId(rng.below(400) as u32),
            level: [DomainLevel::Site, DomainLevel::Device, DomainLevel::Volume]
                [rng.below(3) as usize],
            parent: Some(DomainId(rng.below(400) as u32)),
            shock_ppb_year: PartsPerBillion(rng.next()),
        }),
        7 => Command::Merge(if rng.chance(300) {
            MergeInput::End
        } else {
            let bytes = (0..rng.below(80)).map(|_| rng.next() as u8).collect();
            MergeInput::Round {
                number: RecordNo(rng.below(20)),
                writer: writer(1),
                candidates: vec![Candidate {
                    place: place(1),
                    bytes,
                }],
            }
        }),
        _ => Command::Tick,
    }
}

// covers: REQ-THROW-001
#[test]
fn random_commands_answers_and_moments_never_panic_or_fault() {
    for seed in 0..30 {
        let mut rng = Rng::new(seed);
        let mut bench = Bench::new(&small_settings(1), &four_places());
        for _ in 0..3_000 {
            let command = random_command(&mut rng, &bench);
            let jump = rng.below(4 * DAY_MS);
            bench.now = if rng.chance(100) {
                bench.now.saturating_sub(jump)
            } else {
                bench.now + rng.below(60_000)
            };
            let step = bench.step(command);
            assert!(
                !matches!(step.answer, Answer::Fault(_)),
                "seed {seed}: {step:?}"
            );
            if rng.chance(50) {
                bench.settle(20);
            }
        }
        assert_eq!(bench.archive.fault(), None);
    }
}

// covers: REQ-THROW-002
#[test]
fn random_bytes_give_typed_errors_from_every_decoder() {
    let mut rng = Rng::new(7);
    for _ in 0..20_000 {
        let length = rng.below(120) as usize;
        let mut bytes: Vec<u8> = (0..length).map(|_| rng.next() as u8).collect();
        if rng.chance(500) && !bytes.is_empty() {
            bytes[0] = 1;
        }
        let _ = decode_whole::<ObjectRecord>(&bytes);
        let _ = decode_whole::<PlaceTable>(&bytes);
        let _ = decode_whole::<Fact>(&bytes);
        let _ = SealedRecord::from_bytes(&bytes, &StandHash);
    }
}

// Deliberate break: in crates/smriti-core/src/encoding/reader.rs, `byte` indexes without a
// check: "let byte = self.bytes.get(self.position).copied().ok_or(DecodeError::Truncated)?;"
// becomes "let byte = self.bytes[self.position];".
// Result recorded in docs/deliberate-breaks.md.
