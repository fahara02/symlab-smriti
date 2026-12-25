//! Status: the 3-2-1 picture of every object and of the whole archive, from the index, with
//! the core's own count (guarantee 4: only copies verified within their place's age, once per
//! distinct domain node). Records are read one at a time, so memory does not grow with the
//! archive.

use std::ops::ControlFlow;

use smriti_core::{
    Answer, Command, DecodeError, DeviceGroup, DomainLevel, ObjectId, PlaceAttributes, Spread,
    TimeMs, spread,
};

use crate::engine::Engine;
use crate::error::EngineError;
use crate::index::Index;

/// The 3-2-1 picture of the whole archive: how many objects, and their bytes, meet each part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreeTwoOneTotals {
    /// Objects in the index.
    pub objects: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Objects with at least three valid copies.
    pub three_copies: u64,
    /// Objects on at least two kinds of medium.
    pub two_media: u64,
    /// Objects with a copy offline or at another site.
    pub one_away: u64,
    /// Objects that meet all three parts.
    pub all_three: u64,
    /// The bytes of the objects that meet all three parts.
    pub all_three_bytes: u64,
}

impl ThreeTwoOneTotals {
    /// Counts one object of `bytes` with the spread `seen`.
    fn add(&mut self, bytes: u64, seen: Spread) {
        let rule = seen.rule();
        let one = |count: &mut u64, holds: bool| *count = count.saturating_add(u64::from(holds));
        one(&mut self.objects, true);
        self.bytes = self.bytes.saturating_add(bytes);
        one(&mut self.three_copies, rule.copies);
        one(&mut self.two_media, rule.media);
        one(&mut self.one_away, rule.away);
        one(&mut self.all_three, rule.all());
        if rule.all() {
            self.all_three_bytes = self.all_three_bytes.saturating_add(bytes);
        }
    }
}

impl Index {
    /// The spread of one object's fresh copies over nodes at `level`, at `now`; none for an
    /// object the index does not have.
    pub fn spread_of(
        &self,
        object: ObjectId,
        level: DomainLevel,
        now: TimeMs,
    ) -> Result<Option<Spread>, DecodeError> {
        let record = self.record(object)?;
        Ok(record.map(|record| spread(&record, self.places(), level, now)))
    }

    /// Visits every object's spread in id order until `visit` breaks.
    pub fn for_each_spread(
        &self,
        (level, now): (DomainLevel, TimeMs),
        visit: &mut dyn FnMut(ObjectId, Spread) -> ControlFlow<()>,
    ) -> Result<(), DecodeError> {
        for record in self.records() {
            let record = record?;
            let seen = spread(&record, self.places(), level, now);
            if visit(record.object, seen).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// The 3-2-1 picture of the whole archive at `now`.
    pub fn three_two_one(
        &self,
        level: DomainLevel,
        now: TimeMs,
    ) -> Result<ThreeTwoOneTotals, DecodeError> {
        let mut totals = ThreeTwoOneTotals::default();
        for record in self.records() {
            let record = record?;
            totals.add(record.size.0, spread(&record, self.places(), level, now));
        }
        Ok(totals)
    }
}

impl Engine {
    /// The 3-2-1 picture of the whole archive now, counted at the settings' level.
    pub fn three_two_one(&self) -> Result<ThreeTwoOneTotals, EngineError> {
        let level = self.settings.values().count_level;
        Ok(self.core.index.three_two_one(level, self.core.moment())?)
    }

    /// The spread of one object's copies now, counted at the settings' level.
    pub fn spread(&self, object: ObjectId) -> Result<Option<Spread>, EngineError> {
        let level = self.settings.values().count_level;
        Ok(self
            .core
            .index
            .spread_of(object, level, self.core.moment())?)
    }

    /// Declares a place's medium and offline mark, journaled; the same as before is
    /// `AlreadyHad`. A place's spec declares it at every opening as well.
    pub fn describe_place(&mut self, attributes: PlaceAttributes) -> Result<Answer, EngineError> {
        let answer = self.core.step(&Command::DescribePlace(attributes))?;
        self.run_until_idle()?;
        Ok(answer)
    }

    /// Declares that several disks, each declared as a device, form one device, journaled.
    pub fn group_devices(&mut self, group: DeviceGroup) -> Result<Answer, EngineError> {
        let answer = self.core.step(&Command::GroupDevices(group))?;
        self.run_until_idle()?;
        Ok(answer)
    }
}
