//! The priority classes of the controller, and sets of them. They map onto the core's scheduler
//! classes (guarantee 8), in the same order, with sync last: new work, a person's request,
//! repair, routine check, sync.

use smriti_core::WorkClass;

/// A priority class. The order of [`Class::ALL`] is the order of priority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    /// Objects offered: adopting, picking up.
    New,
    /// A person's request, such as a fetch-back or an approved removal.
    Person,
    /// Copies below their target.
    Repair,
    /// Copies due for a routine check.
    Check,
    /// Comparing with and moving to another engine.
    Sync,
}

impl Class {
    /// Every class, highest priority first.
    pub const ALL: [Class; 5] = [
        Class::New,
        Class::Person,
        Class::Repair,
        Class::Check,
        Class::Sync,
    ];

    /// The core's scheduler class; sync has none, for the core has no sync queue.
    #[must_use]
    pub const fn core_class(self) -> Option<WorkClass> {
        match self {
            Class::New => Some(WorkClass::New),
            Class::Person => Some(WorkClass::Person),
            Class::Repair => Some(WorkClass::Repair),
            Class::Check => Some(WorkClass::Check),
            Class::Sync => None,
        }
    }

    /// The class of a core scheduler class.
    #[must_use]
    pub const fn from_core(class: WorkClass) -> Class {
        match class {
            WorkClass::New => Class::New,
            WorkClass::Person => Class::Person,
            WorkClass::Repair => Class::Repair,
            WorkClass::Check => Class::Check,
        }
    }

    /// The place of the class in [`Class::ALL`], from 0.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Class::New => 0,
            Class::Person => 1,
            Class::Repair => 2,
            Class::Check => 3,
            Class::Sync => 4,
        }
    }

    /// The short name used in the control log and in reports.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Class::New => "new",
            Class::Person => "person",
            Class::Repair => "repair",
            Class::Check => "check",
            Class::Sync => "sync",
        }
    }

    /// The class of a short name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Class> {
        Class::ALL.into_iter().find(|class| class.name() == name)
    }

    /// The bit of the class in a [`ClassSet`].
    const fn bit(self) -> u8 {
        match self {
            Class::New => 1,
            Class::Person => 2,
            Class::Repair => 4,
            Class::Check => 8,
            Class::Sync => 16,
        }
    }
}

/// A set of classes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClassSet(u8);

impl ClassSet {
    /// No class.
    pub const NONE: ClassSet = ClassSet(0);
    /// Every class.
    pub const EVERY: ClassSet = ClassSet(31);

    /// The set of the classes given.
    #[must_use]
    pub fn of(classes: &[Class]) -> ClassSet {
        ClassSet(classes.iter().fold(0, |bits, class| bits | class.bit()))
    }

    /// True when the class is in the set.
    #[must_use]
    pub const fn contains(self, class: Class) -> bool {
        self.0 & class.bit() != 0
    }

    /// The set with the class added.
    #[must_use]
    pub const fn with(self, class: Class) -> ClassSet {
        ClassSet(self.0 | class.bit())
    }

    /// The set with the class taken out.
    #[must_use]
    pub const fn without(self, class: Class) -> ClassSet {
        ClassSet(self.0 & !class.bit())
    }

    /// The classes of the set, highest priority first.
    pub fn iter(self) -> impl Iterator<Item = Class> {
        Class::ALL
            .into_iter()
            .filter(move |class| self.contains(*class))
    }
}

#[cfg(test)]
mod tests {
    use super::{Class, ClassSet};

    // covers: REQ-CONTROL-005
    #[test]
    fn classes_map_onto_the_core_classes_in_order() {
        for class in Class::ALL {
            if let Some(core) = class.core_class() {
                assert_eq!(Class::from_core(core), class);
            }
            assert_eq!(Class::from_name(class.name()), Some(class));
        }
        assert_eq!(Class::Sync.core_class(), None);
        let set = ClassSet::of(&[Class::Repair, Class::Sync]);
        assert!(set.contains(Class::Sync) && !set.contains(Class::New));
        assert_eq!(set.iter().count(), 2);
    }
}
