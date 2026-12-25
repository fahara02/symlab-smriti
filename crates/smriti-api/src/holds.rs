//! People's holds: each with a kind, a reason, a person and its moments, kept in a file. The
//! archive holds an object while any hold on it is open.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::lines_file::{read_whole, write_whole};

/// One hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    /// Its number, never reused.
    pub hold: u64,
    /// The object.
    pub object: String,
    /// Its kind, in the host's words.
    pub kind: String,
    /// Why.
    pub reason: String,
    /// Who.
    pub person: String,
    /// When it was set.
    pub set_ms: u64,
    /// Until when it is meant, if said.
    pub until_ms: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    next: u64,
    holds: Vec<Hold>,
}

/// The open holds.
#[derive(Debug)]
pub struct HoldBook {
    holds: BTreeMap<u64, Hold>,
    next: u64,
    path: PathBuf,
}

impl HoldBook {
    /// Reads the holds kept at `path`.
    pub fn open(path: &Path) -> io::Result<HoldBook> {
        let saved = match read_whole(path)? {
            Some(text) => serde_json::from_str::<Saved>(&text)?,
            None => Saved {
                next: 1,
                holds: Vec::new(),
            },
        };
        let holds = saved
            .holds
            .into_iter()
            .map(|hold| (hold.hold, hold))
            .collect();
        Ok(HoldBook {
            holds,
            next: saved.next.max(1),
            path: path.to_path_buf(),
        })
    }

    /// Opens a hold under the next number.
    pub fn insert(&mut self, mut hold: Hold) -> io::Result<Hold> {
        hold.hold = self.next;
        self.next = self.next.saturating_add(1);
        let _earlier = self.holds.insert(hold.hold, hold.clone());
        self.save()?;
        Ok(hold)
    }

    /// Closes a hold.
    pub fn remove(&mut self, hold: u64) -> io::Result<Option<Hold>> {
        let removed = self.holds.remove(&hold);
        self.save()?;
        Ok(removed)
    }

    /// The open hold numbered `hold`.
    pub fn get(&self, hold: u64) -> Option<&Hold> {
        self.holds.get(&hold)
    }

    /// Open holds on `object`.
    pub fn count_on(&self, object: &str) -> u64 {
        let found = self
            .holds
            .values()
            .filter(|hold| hold.object == object)
            .count();
        u64::try_from(found).unwrap_or(u64::MAX)
    }

    /// Open holds after number `after`, on `object` if given, ascending, at most `limit`.
    pub fn list(&self, object: Option<&str>, after: u64, limit: usize) -> Vec<Hold> {
        self.holds
            .range(after.saturating_add(1)..)
            .map(|(_, hold)| hold)
            .filter(|hold| object.is_none_or(|object| hold.object == object))
            .take(limit)
            .cloned()
            .collect()
    }

    fn save(&self) -> io::Result<()> {
        let saved = Saved {
            next: self.next,
            holds: self.holds.values().cloned().collect(),
        };
        write_whole(&self.path, &serde_json::to_string(&saved)?)
    }
}
