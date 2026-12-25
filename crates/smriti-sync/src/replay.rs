//! The sender's guard against requests the line repeated: a sliding window of the last 128
//! request numbers seen. A request seen before, or older than the window, is not served again;
//! the receiver asks again under a new number for anything it still lacks.

/// The width of the window.
const WIDTH: u64 = 128;

/// Request numbers seen, as a window below the highest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplayWindow {
    /// The highest number seen.
    top: u64,
    /// Bit `k` set: `top - k` was seen.
    seen: u128,
}

impl ReplayWindow {
    /// True, and noted, when `request` was not seen and is not older than the window.
    pub fn accept(&mut self, request: u64) -> bool {
        if request > self.top {
            let shift = request.saturating_sub(self.top);
            self.seen = u32::try_from(shift)
                .ok()
                .and_then(|shift| self.seen.checked_shl(shift))
                .unwrap_or(0)
                | 1;
            self.top = request;
            return true;
        }
        let age = self.top.saturating_sub(request);
        if age >= WIDTH || (self.top == 0 && self.seen == 0 && request == 0) {
            return self.first(request);
        }
        let bit = u32::try_from(age)
            .ok()
            .and_then(|age| 1_u128.checked_shl(age))
            .unwrap_or(0);
        if self.seen & bit != 0 {
            return false;
        }
        self.seen |= bit;
        true
    }

    /// Request 0 before any other is taken once; anything older than the window is refused.
    fn first(&mut self, request: u64) -> bool {
        if request == 0 && self.seen == 0 {
            self.seen = 1;
            return true;
        }
        false
    }
}

#[cfg(test)]
#[allow(clippy::cognitive_complexity)]
mod tests {
    use super::*;

    // covers: REQ-SYNC-009
    #[test]
    fn a_request_is_served_once_and_old_ones_not_at_all() {
        let mut window = ReplayWindow::default();
        assert!(window.accept(5));
        assert!(!window.accept(5));
        assert!(window.accept(3));
        assert!(!window.accept(3));
        assert!(window.accept(400));
        assert!(!window.accept(5));
        assert!(window.accept(399));
        assert!(!window.accept(400));
        let mut fresh = ReplayWindow::default();
        assert!(fresh.accept(0));
        assert!(!fresh.accept(0));
    }
}
