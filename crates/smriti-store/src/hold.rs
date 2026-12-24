//! The table of holds a place has granted: bounded, measured on the place's monotonic clock, and
//! living only as long as the place's running instance.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::error::{PlaceError, Refusal};
use crate::ids::{Mono, PlaceId};
use crate::key::Key;
use crate::place::{HoldStatus, HoldTicket};

/// The holds of one running place instance.
#[derive(Debug)]
pub struct HoldTable {
    place: PlaceId,
    instance: u64,
    holds_max: u32,
    next_number: u64,
    /// Hold number → (key, end). Ended holds are dropped when the table is touched.
    holds: BTreeMap<u64, (Key, Mono)>,
}

impl HoldTable {
    /// An empty table for `place`'s running `instance`, holding at most `holds_max` holds.
    pub fn new(place: PlaceId, instance: u64, holds_max: u32) -> HoldTable {
        HoldTable {
            place,
            instance,
            holds_max,
            next_number: 0,
            holds: BTreeMap::new(),
        }
    }

    /// Grants a hold on `key` from `now` for `duration`.
    pub fn grant(
        &mut self,
        key: &Key,
        now: Mono,
        duration: Duration,
    ) -> Result<HoldTicket, PlaceError> {
        self.drop_ended(now);
        let count = u32::try_from(self.holds.len()).unwrap_or(u32::MAX);
        if count >= self.holds_max {
            return Err(PlaceError::Refused(Refusal::HoldsFull));
        }
        let number = self.next_number;
        self.next_number = number.saturating_add(1);
        let ends = now.plus(duration);
        let _previous = self.holds.insert(number, (key.clone(), ends));
        Ok(HoldTicket {
            place: self.place,
            instance: self.instance,
            number,
            key: key.clone(),
            granted: now,
            ends,
        })
    }

    /// Where `ticket` stands at `now`.
    pub fn status(&mut self, ticket: &HoldTicket, now: Mono) -> Result<HoldStatus, PlaceError> {
        if ticket.place != self.place {
            return Err(PlaceError::Refused(Refusal::ForeignTicket));
        }
        if ticket.instance != self.instance {
            return Ok(HoldStatus::Unknown);
        }
        self.drop_ended(now);
        Ok(match self.holds.get(&ticket.number) {
            Some((_key, ends)) => HoldStatus::Active {
                remaining: ends.since(now),
            },
            // Numbers are never reused within an instance, and only ended holds are dropped.
            None if ticket.number < self.next_number => HoldStatus::Ended,
            None => HoldStatus::Unknown,
        })
    }

    /// The longest time any active hold on `key` still lasts, if any.
    pub fn held_for(&mut self, key: &Key, now: Mono) -> Option<Duration> {
        self.drop_ended(now);
        self.holds
            .values()
            .filter(|(held_key, _ends)| held_key == key)
            .map(|(_key, ends)| ends.since(now))
            .max()
    }

    /// Drops every hold whose end is at or before `now`.
    fn drop_ended(&mut self, now: Mono) {
        self.holds.retain(|_number, (_key, ends)| *ends > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        Key::new("a/b").unwrap()
    }

    #[test]
    fn a_hold_ends_on_the_holders_clock() {
        let mut table = HoldTable::new(PlaceId([1; 16]), 9, 4);
        let ticket = table
            .grant(&key(), Mono(100), Duration::from_nanos(50))
            .unwrap();
        let early = table.status(&ticket, Mono(120)).unwrap();
        assert_eq!(
            early,
            HoldStatus::Active {
                remaining: Duration::from_nanos(30)
            }
        );
        assert_eq!(
            table.held_for(&key(), Mono(149)),
            Some(Duration::from_nanos(1))
        );
        assert_eq!(table.status(&ticket, Mono(150)).unwrap(), HoldStatus::Ended);
        assert_eq!(table.held_for(&key(), Mono(150)), None);
    }

    #[test]
    fn another_instance_does_not_know() {
        let mut table = HoldTable::new(PlaceId([1; 16]), 9, 4);
        let ticket = table
            .grant(&key(), Mono(0), Duration::from_secs(1))
            .unwrap();
        let mut restarted = HoldTable::new(PlaceId([1; 16]), 10, 4);
        assert_eq!(
            restarted.status(&ticket, Mono(0)).unwrap(),
            HoldStatus::Unknown
        );
    }

    #[test]
    fn the_table_is_bounded() {
        let mut table = HoldTable::new(PlaceId([1; 16]), 9, 1);
        let _first = table
            .grant(&key(), Mono(0), Duration::from_secs(1))
            .unwrap();
        let second = table.grant(&key(), Mono(0), Duration::from_secs(1));
        assert!(matches!(
            second,
            Err(PlaceError::Refused(Refusal::HoldsFull))
        ));
    }
}
