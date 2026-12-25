//! Every default and every allowed range, in one place. Each limit has its unit in its name, a
//! reason, and the range the settings check holds it to. Nothing in the logic names a number.

/// A default with the range it may be set within.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    /// The name of the setting, as problems report it.
    pub name: &'static str,
    /// The value when the host sets none.
    pub default: u64,
    /// The smallest allowed value.
    pub min: u64,
    /// The largest allowed value.
    pub max: u64,
}

impl Bound {
    /// True when `value` lies within the range.
    #[must_use]
    pub const fn allows(&self, value: u64) -> bool {
        value >= self.min && value <= self.max
    }
}

/// Objects being worked on at once: those with a wish in flight or a decision pending. 4,096
/// entries keep the window under a megabyte at eight places (DESIGN.md, "State held in memory").
pub const WINDOW_ENTRIES_MAX: Bound = Bound {
    name: "window_entries_max",
    default: 4_096,
    min: 1,
    max: 65_536,
};

/// Slots of each class's queue. 8,192 object ids per class; a full queue refuses, never grows.
pub const QUEUE_SLOTS_MAX: Bound = Bound {
    name: "queue_slots_max",
    default: 8_192,
    min: 1,
    max: 65_536,
};

/// Objects offered and not yet taken into the window. The files wait at the pick-up place, so
/// 1,024 is enough to keep the window full.
pub const INCOMING_SLOTS_MAX: Bound = Bound {
    name: "incoming_slots_max",
    default: 1_024,
    min: 1,
    max: 65_536,
};

/// Places one archive knows. 64 covers every collection we have heard of with room to spare.
pub const PLACES_MAX: Bound = Bound {
    name: "places_max",
    default: 64,
    min: 1,
    max: 255,
};

/// Nodes of the domain tree: sites, devices and volumes together.
pub const DOMAIN_NODES_MAX: Bound = Bound {
    name: "domain_nodes_max",
    default: 256,
    min: 3,
    max: 4_096,
};

/// Facts in one journal record. A record is one append and one fsync per place, so batching
/// pays the fsync (17 to 66 ms on disks) once for many facts.
pub const JOURNAL_BATCH_FACTS_MAX: Bound = Bound {
    name: "journal_batch_facts_max",
    default: 256,
    min: 1,
    max: 4_096,
};

/// Places that must hold a record before it counts as committed. Two, so the loss of one
/// place loses no committed decision; fewer when fewer places are attached.
pub const JOURNAL_COPIES_MIN: Bound = Bound {
    name: "journal_copies_min",
    default: 2,
    min: 1,
    max: 8,
};

/// Object ids asked of the index in one scan.
pub const SCAN_BATCH_MAX: Bound = Bound {
    name: "scan_batch_max",
    default: 64,
    min: 1,
    max: 4_096,
};

/// The time a wish has before it is given up. A minute covers a slow disk and a slow line; a
/// large file's write is a run of wishes, each with its own time.
pub const WISH_DEADLINE_MS: Bound = Bound {
    name: "wish_deadline_ms",
    default: 60_000,
    min: 100,
    max: 3_600_000,
};

/// The duration a removal asks a witness place to hold its copy, measured by the holder on its
/// own monotonic clock. Ten minutes covers the checks and the removal.
pub const HOLD_MS: Bound = Bound {
    name: "hold_ms",
    default: 600_000,
    min: 1_000,
    max: 86_400_000,
};

/// The part of a hold the removal does not use, for clocks that run at different rates and for
/// the time an answer travels. At least one hundredth of the hold, and less than half of it.
pub const HOLD_MARGIN_MS: Bound = Bound {
    name: "hold_margin_ms",
    default: 60_000,
    min: 10,
    max: 43_200_000,
};

/// Copies an object should have, counted once per domain node at the counting level.
pub const COPIES_TARGET: Bound = Bound {
    name: "copies_target",
    default: 3,
    min: 1,
    max: 16,
};

/// Other checked copies a removal needs, on distinct devices. Two by default, and never fewer
/// (DESIGN.md, "Decisions from review").
pub const REMOVAL_DEVICES_MIN: Bound = Bound {
    name: "removal_devices_min",
    default: 2,
    min: 2,
    max: 16,
};

/// Of those, copies at a site other than the removed copy's. One by default, never fewer.
pub const REMOVAL_OTHER_SITES_MIN: Bound = Bound {
    name: "removal_other_sites_min",
    default: 1,
    min: 1,
    max: 16,
};

/// How long before a copy's check runs out its next check is due. A day, so a check is done
/// before the copy stops counting.
pub const CHECK_LEAD_MS: Bound = Bound {
    name: "check_lead_ms",
    default: 86_400_000,
    min: 0,
    max: 2_592_000_000,
};

/// The pause after a scan of the index that found nothing new, before the next scan.
pub const SCAN_IDLE_MS: Bound = Bound {
    name: "scan_idle_ms",
    default: 3_600_000,
    min: 1_000,
    max: 86_400_000,
};

/// Turns of the scheduler's cycle for new work.
pub const SHARE_NEW: Bound = Bound {
    name: "share_new",
    default: 4,
    min: 1,
    max: 16,
};

/// Turns of the cycle for a person's requests.
pub const SHARE_PERSON: Bound = Bound {
    name: "share_person",
    default: 2,
    min: 1,
    max: 16,
};

/// Turns of the cycle for repair.
pub const SHARE_REPAIR: Bound = Bound {
    name: "share_repair",
    default: 2,
    min: 1,
    max: 16,
};

/// Turns of the cycle for routine checks.
pub const SHARE_CHECK: Bound = Bound {
    name: "share_check",
    default: 1,
    min: 1,
    max: 16,
};

/// Times one copy's write is started again after an fsync error or a bad read-back, in one
/// stay of its object in the window.
pub const WRITE_ATTEMPTS_MAX: Bound = Bound {
    name: "write_attempts_max",
    default: 3,
    min: 1,
    max: 10,
};

/// The largest maximum check age of a place: two years, for a disk kept in a drawer.
pub const CHECK_AGE_MAX_MS: Bound = Bound {
    name: "check_age_max_ms",
    default: 2_592_000_000,
    min: 1_000,
    max: 63_072_000_000,
};

/// Foreign digests one object may carry, and the bytes of each one's method and value.
pub const FOREIGN_DIGESTS_MAX: u64 = 4;
/// The longest name of a foreign digest's method.
pub const FOREIGN_METHOD_BYTES_MAX: u64 = 32;
/// The longest foreign digest value.
pub const FOREIGN_VALUE_BYTES_MAX: u64 = 64;
/// Pending facts the journal holds, as a multiple of one record's facts. New work waits beyond.
pub const PENDING_RECORDS_MAX: u64 = 4;
/// Disks one device group may join: more than any striped or mirrored box we have heard of.
pub const GROUP_DISKS_MAX: u64 = 64;
/// Labels one object may carry, and keys one change may set or unset.
pub const LABELS_MAX: u64 = 32;
/// The longest label key.
pub const LABEL_KEY_BYTES_MAX: u64 = 64;
/// The longest label value.
pub const LABEL_VALUE_BYTES_MAX: u64 = 256;
