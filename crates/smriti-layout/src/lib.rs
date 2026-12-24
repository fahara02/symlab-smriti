//! Where objects, manifests and declarations lie on a place.
//!
//! - [`native`]: object folders by OCFL storage extension 0004 (sha256, 3 tuples of 3), each
//!   with its bytes, a small canonical manifest and a sidecar written last; declaration files
//!   and a human-readable spec at the store's root; a listing rebuilt from the files alone.
//! - [`adopted`]: an existing tree `<root>/<source>/<group>/<file>` with JSON manifests beside
//!   the files, read in place, never written; streamed one group at a time; a listing rebuilt
//!   from the files alone, the same bytes on every run.
//! - [`generator`]: an invented tree in the adopted shape, from a seed, for tests.

pub mod adopted;
mod error;
pub mod generator;
pub mod native;
mod object_id;

pub use error::LayoutError;
pub use object_id::{ForeignDigest, ObjectId};
