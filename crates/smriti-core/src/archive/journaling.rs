//! Committing the journal. Pending facts are sealed into one record at a time and appended at
//! every attached place; the record counts once enough places hold it. Only then do its facts
//! count: receipts are given at commit, never earlier (guarantee 2). Places that missed records
//! are brought up to date by shipping, so the journal travels with every copy (guarantee 7).

use crate::archive::state::{Expect, Owner};
use crate::archive::stepper::Stepper;
use crate::base::ids::PlaceId;
use crate::base::units::{DurationMs, RecordNo, TimeMs, WishId};
use crate::journal::chain::Flight;
use crate::model::answer::{WishAnswer, WishFailure};
use crate::model::event::{EventKind, Stop};
use crate::model::fact::Fact;
use crate::model::wish::WishKind;

/// Commits the record in flight when enough places hold it.
pub fn commit_if_held(st: &mut Stepper<'_>) {
    if !st.state.chain.is_held() {
        return;
    }
    let Some(flight) = st.state.chain.commit() else {
        return;
    };
    for wish in flight.sent.keys() {
        st.forget(*wish);
    }
    advance_places(st, &flight);
    let record = &flight.sealed.record;
    st.emit(EventKind::Committed {
        number: record.number,
        hash: flight.sealed.hash,
        facts: flight.facts.clone(),
    });
    for fact in &flight.facts {
        committed(st, fact);
    }
}

/// Places that held every record before this one and hold this one now hold all.
fn advance_places(st: &mut Stepper<'_>, flight: &Flight) {
    let before = flight
        .sealed
        .record
        .previous
        .map_or(RecordNo(0), |link| link.number);
    let number = flight.sealed.record.number;
    for place in &flight.acks {
        if let Some(presence) = st.state.presence.get_mut(place)
            && presence.journal_through == before
        {
            presence.journal_through = number;
        }
    }
}

/// What a committed fact makes happen: receipts, and objects freed to leave the window.
fn committed(st: &mut Stepper<'_>, fact: &Fact) {
    let Some(object) = fact.object().filter(|_| is_work_fact(fact)) else {
        return;
    };
    let Some(entry) = st.state.window.get_mut(object) else {
        st.ensure(false, "work-fact-has-its-entry");
        return;
    };
    let counted = entry.pending_facts > 0;
    entry.pending_facts = entry.pending_facts.saturating_sub(1);
    let first = entry.accepting;
    if matches!(fact, Fact::Stored { .. }) {
        entry.accepting = false;
    }
    st.ensure(counted, "work-fact-counted");
    if let Fact::Stored { place, .. } = fact {
        let place = *place;
        st.emit(EventKind::Receipt {
            object,
            place,
            first,
        });
    }
}

/// True for facts the work on an object makes, which keep it in the window until committed.
#[must_use]
pub fn is_work_fact(fact: &Fact) -> bool {
    match fact {
        Fact::Accepted { .. }
        | Fact::Stored { .. }
        | Fact::Checked { .. }
        | Fact::SetAside { .. }
        | Fact::Witnessed { .. }
        | Fact::Removed { .. } => true,
        Fact::DomainDeclared(_)
        | Fact::PlaceDeclared(_)
        | Fact::Linked { .. }
        | Fact::Withdrawn { .. }
        | Fact::Held { .. }
        | Fact::Released { .. }
        | Fact::RemovalApproved { .. }
        | Fact::Governance(_)
        | Fact::Corrected(_)
        | Fact::CorrectionRevoked(_)
        | Fact::PlaceDescribed(_)
        | Fact::DevicesGrouped(_)
        | Fact::Labelled(_) => false,
    }
}

/// Seals the next record, or sends the one in flight again to places that do not hold it yet
/// once every earlier append was answered.
pub fn send(st: &mut Stepper<'_>) {
    let attached = st.state.attached();
    if attached.is_empty() {
        return;
    }
    let copies_min = st.settings.values().journal_copies_min;
    let Some(flight) = st.state.chain.flight() else {
        let needed = copies_min.min(count(attached.len()));
        let batch = st.settings.values().journal_batch_facts_max;
        let now = st.now();
        if st
            .state
            .chain
            .seal_next((now, batch, needed), st.hasher)
            .is_some()
        {
            append_to(st, &attached);
        }
        return;
    };
    // Once every earlier append was answered, and not before the back-off after a failure.
    if !flight.sent.is_empty() || !flight.retry_after.has_come(st.now()) {
        return;
    }
    let missing: Vec<PlaceId> = attached
        .iter()
        .copied()
        .filter(|place| !flight.acks.contains(place))
        .collect();
    let reachable = count(flight.acks.len()).saturating_add(count(missing.len()));
    if let Some(flight) = st.state.chain.flight_mut() {
        flight.needed = copies_min.min(reachable).max(1);
    }
    append_to(st, &missing);
}

/// The first pause before a journal record is sent again after a failed append.
const RETRY_FIRST_MS: u64 = 1_000;
/// The pause doubles this many times at most (once per failed round).
const RETRY_DOUBLINGS: u32 = 6;
/// The longest pause before a journal record is sent again.
const RETRY_MAX_MS: u64 = 60_000;

/// The length of a list as a count.
fn count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// Asks each of `places` to append the record in flight.
fn append_to(st: &mut Stepper<'_>, places: &[PlaceId]) {
    let Some((number, bytes)) = st
        .state
        .chain
        .flight()
        .map(|flight| (flight.sealed.record.number, flight.bytes.clone()))
    else {
        return;
    };
    for place in places {
        let kind = WishKind::AppendJournal {
            place: *place,
            number,
            bytes: bytes.clone(),
        };
        let wish = st.wish(kind, Owner::Append(*place), Expect::Done);
        if let Some(flight) = st.state.chain.flight_mut() {
            let _new = flight.sent.insert(wish, *place);
        }
    }
}

/// An append was answered.
pub fn on_append(st: &mut Stepper<'_>, place: PlaceId, wish: WishId, answer: &WishAnswer) {
    let st_now = st.now();
    let Some(flight) = st.state.chain.flight_mut() else {
        return;
    };
    let _sent = flight.sent.remove(&wish);
    match answer {
        WishAnswer::Done => {
            let _new = flight.acks.insert(place);
            round_ended(flight, st_now);
        }
        WishAnswer::Failed(WishFailure::JournalConflict) => {
            let number = flight.sealed.record.number;
            let writer = flight.sealed.record.writer;
            stop(st, Stop::Conflict { number, writer });
        }
        WishAnswer::Failed(_) => {
            // A place that could not append (full, or failing) is not asked again at once: the
            // record waits a pause that doubles with each failed round of appends (however many
            // places refused in it), bounded, so an archive whose every place is full rests
            // instead of turning.
            let pause = DurationMs(
                RETRY_FIRST_MS
                    .saturating_mul(2_u64.saturating_pow(flight.failed.min(RETRY_DOUBLINGS))),
            );
            flight.retry_after = st_now.after(pause.min(DurationMs(RETRY_MAX_MS)));
            round_ended(flight, st_now);
        }
        WishAnswer::Published
        | WishAnswer::AlreadyThere
        | WishAnswer::Mismatch
        | WishAnswer::Hashed(_)
        | WishAnswer::NotFound
        | WishAnswer::Held { .. }
        | WishAnswer::Removed
        | WishAnswer::Scanned { .. }
        | WishAnswer::Fetched(_)
        | WishAnswer::Compared { .. } => {}
    }
}

/// Once every append of a round is answered, a round in which any place refused counts once
/// toward the back-off. A pause set in this round lies after now; one from before does not.
fn round_ended(flight: &mut Flight, now: TimeMs) {
    if flight.sent.is_empty() && !flight.retry_after.has_come(now) {
        flight.failed = flight.failed.saturating_add(1);
    }
}

/// A place's journal holds another record: the archive stops for a person.
fn stop(st: &mut Stepper<'_>, stop: Stop) {
    if st.state.stop.is_none() {
        st.state.stop = Some(stop);
        st.emit(EventKind::Stopped(stop));
    }
}

/// Ships records to attached places whose journal lags behind the head.
pub fn ship(st: &mut Stepper<'_>) {
    let Some(head) = st.state.chain.head() else {
        return;
    };
    let now = st.now();
    let lagging: Vec<PlaceId> = st
        .state
        .presence
        .iter()
        .filter(|(_, presence)| presence.attached && presence.ship.is_none())
        .filter(|(_, presence)| presence.ship_after.has_come(now))
        .filter(|(_, presence)| presence.journal_through < head.number)
        .map(|(place, _)| *place)
        .collect();
    for place in lagging {
        let kind = WishKind::ShipJournal {
            place,
            through: head.number,
        };
        let wish = st.wish(kind, Owner::Ship(place, head.number), Expect::Done);
        if let Some(presence) = st.state.presence.get_mut(&place) {
            presence.ship = Some(wish);
        }
    }
}

/// A shipping was answered.
pub fn on_ship(st: &mut Stepper<'_>, place: PlaceId, through: RecordNo, answer: &WishAnswer) {
    let retry_at = st.now().after(st.settings.wish_deadline());
    if let Some(presence) = st.state.presence.get_mut(&place) {
        presence.ship = None;
        if *answer == WishAnswer::Done {
            presence.journal_through = presence.journal_through.max(through);
        } else {
            presence.ship_after = retry_at;
        }
    }
    if *answer == WishAnswer::Failed(WishFailure::JournalConflict) {
        let writer = st.state.chain.writer();
        stop(
            st,
            Stop::Conflict {
                number: through,
                writer,
            },
        );
    }
}
