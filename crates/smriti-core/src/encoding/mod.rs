//! The canonical encoding: one byte form for every fact, record, object record and event, and a
//! strict reader that takes back only the bytes the writer would have written.

pub mod reader;
pub mod units;
pub mod writer;
