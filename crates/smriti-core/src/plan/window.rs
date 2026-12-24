//! The window: the objects being worked on, those with a wish in flight or a fact not yet
//! committed. Fixed in size; the core never holds the whole archive (guarantee 10).

use std::collections::BTreeMap;

use crate::base::ids::ObjectId;
use crate::plan::job::Entry;

/// The objects being worked on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    entries: BTreeMap<ObjectId, Entry>,
    capacity: usize,
}

impl Window {
    /// An empty window for `capacity` objects.
    #[must_use]
    pub fn new(capacity: u64) -> Window {
        Window {
            entries: BTreeMap::new(),
            capacity: usize::try_from(capacity).unwrap_or(usize::MAX),
        }
    }

    /// The number of objects in.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The capacity.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// True when the object is in.
    #[must_use]
    pub fn contains(&self, object: ObjectId) -> bool {
        self.entries.contains_key(&object)
    }

    /// Brings an object in. The caller checked the room.
    pub fn insert(&mut self, object: ObjectId, entry: Entry) {
        let _replaced = self.entries.insert(object, entry);
    }

    /// The entry of an object.
    #[must_use]
    pub fn get(&self, object: ObjectId) -> Option<&Entry> {
        self.entries.get(&object)
    }

    /// The entry of an object, to change.
    pub fn get_mut(&mut self, object: ObjectId) -> Option<&mut Entry> {
        self.entries.get_mut(&object)
    }

    /// Lets an object go.
    pub fn remove(&mut self, object: ObjectId) -> Option<Entry> {
        self.entries.remove(&object)
    }

    /// The objects in, by id.
    pub fn objects(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.entries.keys().copied()
    }

    /// The entries, by object id.
    pub fn entries(&self) -> impl Iterator<Item = (&ObjectId, &Entry)> {
        self.entries.iter()
    }
}
