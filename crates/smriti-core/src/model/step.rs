//! A step: everything one command caused.

use crate::base::units::TimeMs;
use crate::model::event::Event;
use crate::model::outcome::{Answer, Failure};
use crate::model::wish::Wish;

/// Everything one command caused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The answer to the command.
    pub answer: Answer,
    /// New events, in order.
    pub events: Vec<Event>,
    /// New wishes.
    pub wishes: Vec<Wish>,
    /// Faults of the world met on the way.
    pub failures: Vec<Failure>,
    /// The next moment something falls due by itself. The host sends a `Tick` then; earlier
    /// ticks change nothing. `None`: nothing waits.
    pub next_deadline: Option<TimeMs>,
}

impl Step {
    /// An empty step with this answer.
    #[must_use]
    pub const fn new(answer: Answer) -> Step {
        Step {
            answer,
            events: Vec::new(),
            wishes: Vec::new(),
            failures: Vec::new(),
            next_deadline: None,
        }
    }
}
