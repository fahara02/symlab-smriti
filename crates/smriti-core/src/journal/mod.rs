//! The journal: the chain this engine writes, batched and committed by enough places, and the
//! streaming merge of every place's journal at opening.

pub mod chain;
pub mod merge;
