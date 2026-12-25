//! # smriti-views
//!
//! Views for people, and the lock that lets one engine at a time change them on a shared
//! folder.
//!
//! - [`rebuild_view`] builds a folder tree of reflink clones of the current objects at one
//!   place, named by a [`NamingRule`] over the original names or labels. Objects retired by a
//!   correction and withdrawn objects are hidden; copies the journal does not account for are
//!   counted in the [`ViewReport`], never shown. The tree is built new and switched in by
//!   renaming a link, so people see the old tree or the new one. A refused reflink stops with
//!   its reason ([`ViewError::ReflinkRefused`]) unless a person allowed copying. A place with
//!   no journal record but signs of one stops with [`ViewError::JournalMissing`].
//! - [`ShareLock`] is created with a no-replace create, renewed on a period, taken over when
//!   stale by the share's own clock, and confirmed before every switch. Taking it gives a
//!   [`LockOutcome`].
//!
//! A view never counts as a copy and cannot change the original: a reflink is copy-on-write.
//! Hard links are never made.

mod build;
mod error;
mod lock;
mod lock_file;
mod naming;
mod switch;

pub use build::{CopyPermission, ViewReport, ViewSource, ViewSpec, rebuild_view};
pub use error::{JournalSign, LockError, ViewError};
pub use lock::{LOCK_FILE, LockOutcome, LockOwner, LockTiming, ShareLock};
pub use lock_file::{Holder, LOCK_HEADER, LockHolder, OWNER_NAME_BYTES_MAX};
pub use naming::{LabelSource, Naming, NamingRule, UNLABELLED, UNNAMED_FOLDER};
pub use switch::{CURRENT_LINK, TREES_FOLDER, current_generation};
