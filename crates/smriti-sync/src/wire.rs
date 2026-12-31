//! Frames on the line and their bytes. Every frame is a kind byte, its fields (whole numbers as
//! LEB128, signed ones zigzagged, ids and digests as their bytes, lists with their length
//! first), and an 8-byte BLAKE3 tag of all that. A frame whose tag does not match was damaged
//! on the line and is dropped; a frame that does not fit its limits is refused with a typed
//! error, never a panic.

use smriti_core::ObjectId;

use crate::cell::Cell;
use crate::coding::Range;
use crate::element::{ELEMENT_BYTES, Part};
use crate::wire_reader::{Reader, Writer};

/// The most cells one `Symbols` frame carries.
pub const FRAME_CELLS_MAX: u32 = 64;
/// The most bytes one piece may have.
pub const PIECE_BYTES_MAX: u32 = 1 << 24;
/// The most digests a piece's proof may have: a tree of 2^32 pieces.
pub const PROOF_MAX: u32 = 32;
/// Bytes of the tag at the end of every frame.
const TAG_BYTES: usize = 8;
/// The context of the tag's key derivation.
const TAG_CONTEXT: &str = "smriti-sync 2026-12 frame tag";

/// Why bytes are not a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WireError {
    /// The bytes end before the frame does.
    Short,
    /// The tag does not match: damaged on the line.
    Tag,
    /// No frame has this kind byte.
    Kind(u8),
    /// A field does not fit its limits; the text names which.
    Limit(&'static str),
    /// Bytes are left after the frame.
    Trailing,
}

/// Asks the teller for a range of cells of a part, in a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    /// The session, which also keys every digest.
    pub session: u64,
    /// The part of the id space.
    pub part: Part,
    /// The cells.
    pub range: Range,
}

/// Cells of the teller's coded stream, from `start` on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbols {
    /// The session.
    pub session: u64,
    /// The part of the id space.
    pub part: Part,
    /// The teller's snapshot digest.
    pub snapshot: [u8; 32],
    /// The index of the first cell.
    pub start: u64,
    /// The cells, at most `FRAME_CELLS_MAX`.
    pub cells: Vec<Cell>,
}

/// What the sender says of an object before its pieces: its size, its piece size and the root
/// of its piece tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// The request it answers.
    pub request: u64,
    /// The object.
    pub object: ObjectId,
    /// Its size in bytes.
    pub size: u64,
    /// The size of every piece but the last.
    pub piece_size: u32,
    /// The root of the piece tree, bound to the object, its size and its piece size.
    pub root: [u8; 32],
}

/// Asks for `count` pieces of an object from piece `first` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The request number: unique and rising on the asking side.
    pub request: u64,
    /// The object.
    pub object: ObjectId,
    /// The first piece.
    pub first: u32,
    /// How many pieces.
    pub count: u32,
}

/// One piece of an object, with the digests that prove it against the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// The request it answers.
    pub request: u64,
    /// The object.
    pub object: ObjectId,
    /// The piece's index.
    pub index: u32,
    /// Its bytes.
    pub bytes: Vec<u8>,
    /// The sibling digests from the piece up to the top.
    pub proof: Vec<[u8; 32]>,
}

/// A frame on the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// Cells wanted.
    Want(Want),
    /// Cells told.
    Symbols(Symbols),
    /// Asks for an object's header.
    Open {
        /// The request number.
        request: u64,
        /// The object.
        object: ObjectId,
    },
    /// An object's header.
    Header(Header),
    /// The sender does not hold the object (any more).
    NoSuch {
        /// The request it answers.
        request: u64,
        /// The object.
        object: ObjectId,
    },
    /// Pieces wanted.
    Ask(Ask),
    /// A piece.
    Piece(Piece),
}

/// The frame's bytes, with its tag.
#[must_use]
pub fn encode(frame: &Frame) -> Vec<u8> {
    let mut out = Writer::default();
    match frame {
        Frame::Want(want) => write_want(&mut out, want),
        Frame::Symbols(symbols) => write_symbols(&mut out, symbols),
        Frame::Open { request, object } => write_object_request(&mut out, 3, *request, object),
        Frame::Header(header) => write_header(&mut out, header),
        Frame::NoSuch { request, object } => write_object_request(&mut out, 5, *request, object),
        Frame::Ask(ask) => write_ask(&mut out, ask),
        Frame::Piece(piece) => write_piece(&mut out, piece),
    }
    let mut bytes = out.into_bytes();
    let tag = tag_of(&bytes);
    bytes.extend_from_slice(&tag);
    bytes
}

/// A body with its tag: the bytes a peer would send. The tag guards against damage on the line,
/// not against a hostile peer, who can tag anything; so every body is parsed with care.
#[must_use]
pub fn seal(body: &[u8]) -> Vec<u8> {
    let mut bytes = body.to_vec();
    bytes.extend_from_slice(&tag_of(body));
    bytes
}

/// The frame of `bytes`, checked against its tag and its limits.
///
/// # Errors
///
/// A `WireError` when the bytes are damaged, cut, too long or out of limits.
pub fn decode(bytes: &[u8]) -> Result<Frame, WireError> {
    let body_len = bytes.len().checked_sub(TAG_BYTES).ok_or(WireError::Short)?;
    let (body, tag) = bytes.split_at_checked(body_len).ok_or(WireError::Short)?;
    if tag_of(body).as_slice() != tag {
        return Err(WireError::Tag);
    }
    let mut input = Reader::new(body);
    let frame = match input.byte()? {
        1 => Frame::Want(read_want(&mut input)?),
        2 => Frame::Symbols(read_symbols(&mut input)?),
        3 => {
            let (request, object) = read_object_request(&mut input)?;
            Frame::Open { request, object }
        }
        4 => Frame::Header(read_header(&mut input)?),
        5 => {
            let (request, object) = read_object_request(&mut input)?;
            Frame::NoSuch { request, object }
        }
        6 => Frame::Ask(read_ask(&mut input)?),
        7 => Frame::Piece(read_piece(&mut input)?),
        other => return Err(WireError::Kind(other)),
    };
    input.finish()?;
    Ok(frame)
}

/// The tag of a frame's body.
fn tag_of(body: &[u8]) -> [u8; TAG_BYTES] {
    let mut hasher = blake3::Hasher::new_derive_key(TAG_CONTEXT);
    let _hasher = hasher.update(body);
    let digest = hasher.finalize();
    let mut tag = [0_u8; TAG_BYTES];
    for (slot, byte) in tag.iter_mut().zip(digest.as_bytes().iter()) {
        *slot = *byte;
    }
    tag
}

/// Writes a part.
fn write_part(out: &mut Writer, part: Part) {
    out.byte(part.bits);
    out.varint(u64::from(part.value));
}

/// Reads a part and checks it.
fn read_part(input: &mut Reader<'_>) -> Result<Part, WireError> {
    let bits = input.byte()?;
    let value = input.narrow::<u32>("part")?;
    let part = Part { bits, value };
    if !part.is_valid() {
        return Err(WireError::Limit("part"));
    }
    Ok(part)
}

/// Writes a `Want`.
fn write_want(out: &mut Writer, want: &Want) {
    out.byte(1);
    out.varint(want.session);
    write_part(out, want.part);
    out.varint(want.range.start);
    out.varint(u64::from(want.range.count));
}

/// Reads a `Want`.
fn read_want(input: &mut Reader<'_>) -> Result<Want, WireError> {
    let session = input.varint()?;
    let part = read_part(input)?;
    let start = input.varint()?;
    let count = input.narrow::<u32>("count")?;
    let range = Range { start, count };
    Ok(Want {
        session,
        part,
        range,
    })
}

/// Writes a `Symbols`.
fn write_symbols(out: &mut Writer, symbols: &Symbols) {
    out.byte(2);
    out.varint(symbols.session);
    write_part(out, symbols.part);
    out.fixed(&symbols.snapshot);
    out.varint(symbols.start);
    out.varint(u64::try_from(symbols.cells.len()).unwrap_or(u64::MAX));
    for cell in &symbols.cells {
        out.fixed(&cell.sum);
        out.fixed(&cell.check.to_le_bytes());
        out.zigzag(cell.count);
    }
}

/// Reads a `Symbols`.
fn read_symbols(input: &mut Reader<'_>) -> Result<Symbols, WireError> {
    let session = input.varint()?;
    let part = read_part(input)?;
    let snapshot = input.fixed::<32>()?;
    let start = input.varint()?;
    let count = input.narrow::<u32>("cells")?;
    if count > FRAME_CELLS_MAX {
        return Err(WireError::Limit("cells"));
    }
    let mut cells = Vec::new();
    for _ in 0..count {
        let sum = input.fixed::<ELEMENT_BYTES>()?;
        let check = u64::from_le_bytes(input.fixed::<8>()?);
        let count = input.zigzag()?;
        cells.push(Cell { sum, check, count });
    }
    Ok(Symbols {
        session,
        part,
        snapshot,
        start,
        cells,
    })
}

/// Writes an `Open` or a `NoSuch`.
fn write_object_request(out: &mut Writer, kind: u8, request: u64, object: &ObjectId) {
    out.byte(kind);
    out.varint(request);
    out.fixed(&object.0);
}

/// Reads the fields of an `Open` or a `NoSuch`.
fn read_object_request(input: &mut Reader<'_>) -> Result<(u64, ObjectId), WireError> {
    let request = input.varint()?;
    let object = ObjectId(input.fixed::<32>()?);
    Ok((request, object))
}

/// Writes a `Header`.
fn write_header(out: &mut Writer, header: &Header) {
    out.byte(4);
    out.varint(header.request);
    out.fixed(&header.object.0);
    out.varint(header.size);
    out.varint(u64::from(header.piece_size));
    out.fixed(&header.root);
}

/// Reads a `Header`.
fn read_header(input: &mut Reader<'_>) -> Result<Header, WireError> {
    let (request, object) = read_object_request(input)?;
    let size = input.varint()?;
    let piece_size = input.narrow::<u32>("piece size")?;
    let root = input.fixed::<32>()?;
    Ok(Header {
        request,
        object,
        size,
        piece_size,
        root,
    })
}

/// Writes an `Ask`.
fn write_ask(out: &mut Writer, ask: &Ask) {
    out.byte(6);
    out.varint(ask.request);
    out.fixed(&ask.object.0);
    out.varint(u64::from(ask.first));
    out.varint(u64::from(ask.count));
}

/// Reads an `Ask`.
fn read_ask(input: &mut Reader<'_>) -> Result<Ask, WireError> {
    let (request, object) = read_object_request(input)?;
    let first = input.narrow::<u32>("first")?;
    let count = input.narrow::<u32>("count")?;
    Ok(Ask {
        request,
        object,
        first,
        count,
    })
}

/// Writes a `Piece`.
fn write_piece(out: &mut Writer, piece: &Piece) {
    out.byte(7);
    out.varint(piece.request);
    out.fixed(&piece.object.0);
    out.varint(u64::from(piece.index));
    out.blob(&piece.bytes);
    out.varint(u64::try_from(piece.proof.len()).unwrap_or(u64::MAX));
    for digest in &piece.proof {
        out.fixed(digest);
    }
}

/// Reads a `Piece`.
fn read_piece(input: &mut Reader<'_>) -> Result<Piece, WireError> {
    let (request, object) = read_object_request(input)?;
    let index = input.narrow::<u32>("index")?;
    let bytes = input.blob(PIECE_BYTES_MAX)?;
    let digests = input.narrow::<u32>("proof")?;
    if digests > PROOF_MAX {
        return Err(WireError::Limit("proof"));
    }
    let mut proof = Vec::new();
    for _ in 0..digests {
        proof.push(input.fixed::<32>()?);
    }
    Ok(Piece {
        request,
        object,
        index,
        bytes,
        proof,
    })
}
