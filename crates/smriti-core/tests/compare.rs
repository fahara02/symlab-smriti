//! Comparison with another engine, from the core's side: the compare wish, its pages, the pulls
//! and the end event. The sync edge itself is tested in `crates/smriti-sync`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    missing_docs,
    unused_results
)]
#![allow(
    clippy::wildcard_enum_match_arm,
    clippy::too_many_lines,
    clippy::cognitive_complexity
)]

use smriti_core::*;

struct Stand;
impl ChainHash for Stand {
    fn digest(&self, bytes: &[u8]) -> RecordHash {
        let mut out = [0; 32];
        out[..8].copy_from_slice(&fnv1a(bytes).to_le_bytes());
        RecordHash(out)
    }
}

const PEER: PeerId = PeerId([0x51; 16]);

fn object(n: u8) -> ObjectId {
    ObjectId([n; 32])
}

fn running() -> Archive<Stand> {
    let settings = Settings::check(&SettingsDraft::new(PlaceId([7; 16]))).unwrap();
    let (mut archive, _) = Archive::open(settings, Stand, TimeMs(0), Epoch(1));
    archive.step(TimeMs(1), &Command::Merge(MergeInput::End));
    assert!(archive.is_running());
    archive
}

fn compare_wish(step: &Step) -> Wish {
    step.wishes
        .iter()
        .find(|wish| matches!(wish.kind, WishKind::Compare { .. }))
        .cloned()
        .expect("a compare wish")
}

fn pulls(step: &Step) -> Vec<(WishId, ObjectId)> {
    step.wishes
        .iter()
        .filter_map(|wish| match wish.kind {
            WishKind::Pull { object, .. } => Some((wish.id, object)),
            _ => None,
        })
        .collect()
}

fn page(objects: Vec<ObjectId>, end: bool) -> WishAnswer {
    let tally = CompareTally {
        missing_here: 3,
        ..CompareTally::default()
    };
    WishAnswer::Compared {
        missing_here: objects,
        end,
        tally,
    }
}

// covers: REQ-SYNC-020
#[test]
fn a_comparison_pulls_page_by_page_and_ends_with_its_tally() {
    let mut archive = running();
    let step = archive.step(TimeMs(2), &Command::Compare { peer: PEER });
    let first = compare_wish(&step);
    assert_eq!(
        first.kind,
        WishKind::Compare {
            peer: PEER,
            after: None,
            limit: COMPARE_PAGE_MAX
        }
    );
    assert_eq!(first.deadline, TimeMs(2).after(COMPARE_DEADLINE));
    let again = archive.step(TimeMs(3), &Command::Compare { peer: PEER });
    assert_eq!(again.answer, Answer::AlreadyHad);
    let other = PeerId([0x52; 16]);
    let busy = archive.step(TimeMs(3), &Command::Compare { peer: other });
    assert_eq!(busy.answer, Answer::Refused(Refused::Comparing));

    let answer = page(vec![object(1), object(2)], false);
    let step = archive.step(
        TimeMs(4),
        &Command::Answer {
            wish: first.id,
            answer,
        },
    );
    let asked = pulls(&step);
    assert_eq!(
        asked.iter().map(|p| p.1).collect::<Vec<_>>(),
        vec![object(1), object(2)]
    );
    assert!(
        step.wishes
            .iter()
            .all(|w| !matches!(w.kind, WishKind::Compare { .. }))
    );
    let step = archive.step(
        TimeMs(5),
        &Command::Answer {
            wish: asked[0].0,
            answer: WishAnswer::Done,
        },
    );
    assert!(step.wishes.is_empty(), "the next page waits for every pull");
    let failed = WishAnswer::Failed(WishFailure::Unreachable);
    let step = archive.step(
        TimeMs(6),
        &Command::Answer {
            wish: asked[1].0,
            answer: failed,
        },
    );
    assert_eq!(step.failures.len(), 1);
    let second = compare_wish(&step);
    assert!(matches!(second.kind, WishKind::Compare { after: Some(a), .. } if a == object(2)));

    let step = archive.step(
        TimeMs(7),
        &Command::Answer {
            wish: second.id,
            answer: page(vec![object(3)], true),
        },
    );
    let last = pulls(&step);
    let step = archive.step(
        TimeMs(8),
        &Command::Answer {
            wish: last[0].0,
            answer: WishAnswer::Done,
        },
    );
    let ended = step.events.iter().find_map(|event| match &event.kind {
        EventKind::Compared {
            pulled,
            complete,
            tally,
            ..
        } => Some((*pulled, *complete, *tally)),
        _ => None,
    });
    let (pulled, complete, tally) = ended.expect("the end event");
    assert_eq!((pulled, complete, tally.missing_here), (2, true, 3));
    let step = archive.step(TimeMs(9), &Command::Compare { peer: other });
    assert!(
        step.wishes
            .iter()
            .any(|w| matches!(w.kind, WishKind::Compare { .. }))
    );
}

// covers: REQ-SYNC-021
#[test]
fn a_page_over_its_limit_or_out_of_order_is_refused_and_ends_the_comparison() {
    let mut archive = running();
    let step = archive.step(TimeMs(2), &Command::Compare { peer: PEER });
    let wish = compare_wish(&step);
    let too_many: Vec<ObjectId> = (0..=COMPARE_PAGE_MAX)
        .map(|n| {
            let mut id = [0; 32];
            id[..4].copy_from_slice(&n.to_be_bytes());
            ObjectId(id)
        })
        .collect();
    let step = archive.step(
        TimeMs(3),
        &Command::Answer {
            wish: wish.id,
            answer: page(too_many, true),
        },
    );
    assert!(matches!(
        step.answer,
        Answer::Refused(Refused::Malformed(_))
    ));
    assert!(
        pulls(&step).is_empty(),
        "nothing of a page over its limit is pulled"
    );
    assert!(step.events.iter().any(|e| matches!(
        e.kind,
        EventKind::Compared {
            complete: false,
            ..
        }
    )));

    let step = archive.step(TimeMs(4), &Command::Compare { peer: PEER });
    let wish = compare_wish(&step);
    let backwards = page(vec![object(9), object(8)], true);
    let step = archive.step(
        TimeMs(5),
        &Command::Answer {
            wish: wish.id,
            answer: backwards,
        },
    );
    assert!(matches!(
        step.answer,
        Answer::Refused(Refused::Malformed(_))
    ));
    assert!(pulls(&step).is_empty());
}

// covers: REQ-SYNC-020
#[test]
fn a_comparison_given_up_at_its_deadline_ends_incomplete() {
    let mut archive = running();
    archive.step(TimeMs(2), &Command::Compare { peer: PEER });
    let late = TimeMs(2).after(COMPARE_DEADLINE).after(DurationMs(1));
    let step = archive.step(late, &Command::Tick);
    assert!(step.events.iter().any(|e| matches!(
        e.kind,
        EventKind::Compared {
            complete: false,
            ..
        }
    )));
}

// covers: REQ-SYNC-022
#[test]
fn the_compared_pair_shows_presence_and_ignores_local_decisions() {
    let mut record = ObjectRecord::new(object(4), ByteCount(10), None);
    let plain = compare_entry(&record, &Stand);
    assert_eq!(plain.state.presence, Presence::Lacking);
    record.withdrawn = true;
    record.held = true;
    assert_eq!(compare_entry(&record, &Stand), plain);
    record.copies.push(CopyRecord {
        place: PlaceId([1; 16]),
        state: CopyState::Verified { at: TimeMs(5) },
    });
    let held = compare_entry(&record, &Stand);
    assert_eq!(
        (held.state.presence, held.state.manifest),
        (Presence::Held, plain.state.manifest)
    );
    record.copies = vec![CopyRecord {
        place: PlaceId([1; 16]),
        state: CopyState::Removed,
    }];
    assert_eq!(
        compare_entry(&record, &Stand).state.presence,
        Presence::Retired
    );
    record.size = ByteCount(11);
    assert_ne!(
        compare_entry(&record, &Stand).state.manifest,
        plain.state.manifest
    );
    let bytes = held.state.to_bytes();
    assert_eq!(CompareState::from_bytes(bytes), Some(held.state));
}
