//! The small manifest of one native object: plain text, one fact per line, in one canonical
//! order, so the same object always gives the same bytes and plain tools can read it.
//!
//! ```text
//! smriti-object-manifest 1
//! id <64 hex>
//! size <bytes>
//! origin <text, percent-encoded>
//! derived-from <64 hex>          (at most once)
//! foreign <method> <value>       (any number, sorted)
//! name <text, percent-encoded>   (any number, sorted)
//! ```

use crate::object_id::{ForeignDigest, ObjectId};

/// The first line of every manifest; the number is the format's version.
pub const MANIFEST_HEADER: &str = "smriti-object-manifest 1";
/// Longest manifest accepted when reading, in bytes.
pub const MANIFEST_BYTES_MAX: u64 = 65_536;

/// What is known of one object when it is accepted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectManifest {
    /// SHA-256 of the whole file.
    pub id: ObjectId,
    /// Size in bytes.
    pub size: u64,
    /// Where it came from, in the sender's words.
    pub origin: String,
    /// The object it was derived from, if any.
    pub derived_from: Option<ObjectId>,
    /// Hashes the sender computed by its own methods.
    pub foreign: Vec<ForeignDigest>,
    /// The names people gave it.
    pub names: Vec<String>,
}

/// Why a text is not a canonical manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ManifestProblem {
    /// The first line is not [`MANIFEST_HEADER`].
    Header,
    /// A line this format does not have, or a fact out of its order.
    Line(String),
    /// A required fact is missing.
    Missing(&'static str),
    /// The text is valid but not in canonical form (order, encoding, ending).
    NotCanonical,
    /// The text is not UTF-8 or too long.
    Bytes,
}

impl ObjectManifest {
    /// The canonical text: names and foreign digests sorted, text percent-encoded.
    pub fn encode(&self) -> String {
        let mut text = format!("{MANIFEST_HEADER}\nid {}\nsize {}\n", self.id, self.size);
        text.push_str(&format!("origin {}\n", percent_encode(&self.origin)));
        if let Some(origin) = self.derived_from {
            text.push_str(&format!("derived-from {origin}\n"));
        }
        let mut foreign = self.foreign.clone();
        foreign.sort();
        for digest in &foreign {
            let value = percent_encode(&digest.value);
            text.push_str(&format!(
                "foreign {} {value}\n",
                percent_encode(&digest.method)
            ));
        }
        let mut names = self.names.clone();
        names.sort();
        for name in &names {
            text.push_str(&format!("name {}\n", percent_encode(name)));
        }
        text
    }

    /// Reads a manifest, refusing any text that is not exactly the canonical form.
    pub fn decode(text: &str) -> Result<ObjectManifest, ManifestProblem> {
        let mut lines = text.lines();
        if lines.next() != Some(MANIFEST_HEADER) {
            return Err(ManifestProblem::Header);
        }
        let mut manifest = ObjectManifest::default();
        let mut seen = Seen::default();
        for line in lines {
            read_line(&mut manifest, &mut seen, line)?;
        }
        if !seen.id || !seen.size || !seen.origin {
            return Err(ManifestProblem::Missing("id, size and origin"));
        }
        if manifest.encode() != text {
            return Err(ManifestProblem::NotCanonical);
        }
        Ok(manifest)
    }
}

/// Which required facts were read.
#[derive(Default)]
struct Seen {
    id: bool,
    size: bool,
    origin: bool,
}

fn read_line(
    manifest: &mut ObjectManifest,
    seen: &mut Seen,
    line: &str,
) -> Result<(), ManifestProblem> {
    let bad = || ManifestProblem::Line(line.to_owned());
    let (word, rest) = line.split_once(' ').ok_or_else(bad)?;
    match word {
        "id" => {
            manifest.id = ObjectId::from_hex(rest).ok_or_else(bad)?;
            seen.id = true;
        }
        "size" => {
            manifest.size = rest.parse().map_err(|_number| bad())?;
            seen.size = true;
        }
        "origin" => {
            manifest.origin = percent_decode(rest).ok_or_else(bad)?;
            seen.origin = true;
        }
        "derived-from" => manifest.derived_from = Some(ObjectId::from_hex(rest).ok_or_else(bad)?),
        "foreign" => manifest.foreign.push(read_foreign(rest).ok_or_else(bad)?),
        "name" => manifest.names.push(percent_decode(rest).ok_or_else(bad)?),
        _other => return Err(bad()),
    }
    Ok(())
}

fn read_foreign(rest: &str) -> Option<ForeignDigest> {
    let (method, value) = rest.split_once(' ')?;
    Some(ForeignDigest {
        method: percent_decode(method)?,
        value: percent_decode(value)?,
    })
}

/// Percent-encodes every byte outside `!`..`~`, and `%` itself, so a value is one word.
pub fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_graphic() && byte != b'%' {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Reverses [`percent_encode`]; `None` for a malformed escape or bytes that are not UTF-8.
pub fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'%' {
            let pair = tail.get(..2)?;
            let pair_text = std::str::from_utf8(pair).ok()?;
            bytes.push(u8::from_str_radix(pair_text, 16).ok()?);
            rest = tail.get(2..)?;
        } else {
            bytes.push(first);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ObjectManifest {
        ObjectManifest {
            id: ObjectId([1; 32]),
            size: 42,
            origin: "source a, desk 2".to_owned(),
            derived_from: Some(ObjectId([2; 32])),
            foreign: vec![ForeignDigest {
                method: "m1".to_owned(),
                value: "v 1".to_owned(),
            }],
            names: vec!["zeta file.dat".to_owned(), "alpha%.dat".to_owned()],
        }
    }

    #[test]
    fn encoding_round_trips_and_is_canonical() {
        let text = sample().encode();
        let decoded = ObjectManifest::decode(&text).unwrap();
        assert_eq!(decoded.encode(), text);
        assert_eq!(decoded.names, vec!["alpha%.dat", "zeta file.dat"]);
        assert!(text.contains("origin source%20a,%20desk%202\n"));
    }

    #[test]
    fn non_canonical_text_is_refused() {
        let text = sample().encode();
        let swapped = text.replace(
            "name alpha%25.dat\nname zeta%20file.dat\n",
            "name zeta%20file.dat\nname alpha%25.dat\n",
        );
        assert_eq!(
            ObjectManifest::decode(&swapped),
            Err(ManifestProblem::NotCanonical)
        );
        assert!(ObjectManifest::decode(&text.replace("size 42", "size 042")).is_err());
        assert!(ObjectManifest::decode(&format!("{text}extra 1\n")).is_err());
        assert_eq!(
            ObjectManifest::decode("other"),
            Err(ManifestProblem::Header)
        );
    }
}
