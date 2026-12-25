//! Swarm testing: every seed draws its own fault mix, and any fault may be switched off
//! altogether, so faults that would hide one another in a fixed mix are met alone too (Groce et
//! al., "Swarm testing", 2012).

use super::rng::Rng;
use super::setup::DAY_MS;

/// Mean times between faults of each kind, in days (0: off), and the medium and edge rates.
#[derive(Clone, Copy, Debug, Default)]
pub struct Swarm {
    pub corruption_days: u64,
    pub hand_removal_days: u64,
    pub latent_error_days: u64,
    pub place_loss_days: u64,
    pub away_days: u64,
    pub power_cut_days: u64,
    pub holder_restart_days: u64,
    pub core_crash_days: u64,
    pub clock_jump_days: u64,
    pub old_disk_days: u64,
    pub person_days: u64,
    pub narrow_field_days: u64,
    /// Thousandths of stores whose flushes lie.
    pub lying_stores: u64,
    pub flush_fails: u64,
    pub torn_writes: u64,
    pub misdirected_writes: u64,
    pub full: u64,
    pub io_errors: u64,
    /// Thousandths of answers lost, so the wish runs out.
    pub answer_lost: u64,
    /// Thousandths of answers sent twice.
    pub answer_doubled: u64,
    /// Thousandths of commands sent with an old moment.
    pub stale_moment: u64,
}

impl Swarm {
    /// Draws one seed's mix. Each fault is off with a chance of one in three.
    pub fn draw(rng: &mut Rng) -> Swarm {
        let mut days = |usual: u64| {
            if rng.chance(333) {
                0
            } else {
                rng.between(usual / 2, usual * 2)
            }
        };
        let corruption_days = days(60);
        let hand_removal_days = days(120);
        let latent_error_days = days(120);
        let place_loss_days = days(240);
        let away_days = days(30);
        let power_cut_days = days(60);
        let holder_restart_days = days(45);
        let core_crash_days = days(40);
        let clock_jump_days = days(90);
        let old_disk_days = days(200);
        let person_days = days(20);
        let narrow_field_days = days(200);
        let mut rate = |usual: u64| {
            if rng.chance(333) {
                0
            } else {
                rng.between(0, usual * 2)
            }
        };
        Swarm {
            corruption_days,
            hand_removal_days,
            latent_error_days,
            place_loss_days,
            away_days,
            power_cut_days,
            holder_restart_days,
            core_crash_days,
            clock_jump_days,
            old_disk_days,
            person_days,
            narrow_field_days,
            lying_stores: rate(150),
            flush_fails: rate(20),
            torn_writes: rate(20),
            misdirected_writes: rate(10),
            full: rate(10),
            io_errors: rate(10),
            answer_lost: rate(10),
            answer_doubled: rate(20),
            stale_moment: rate(20),
        }
    }

    /// No faults at all.
    pub fn calm() -> Swarm {
        Swarm::default()
    }

    /// The next moment of a fault whose mean gap is `days`, or none when it is off.
    pub fn next_after(rng: &mut Rng, now: u64, days: u64) -> Option<u64> {
        if days == 0 {
            return None;
        }
        let mean = days * DAY_MS;
        Some(now + rng.between(mean / 4, mean * 7 / 4).max(1))
    }
}
