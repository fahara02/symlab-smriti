//! The declaration files written at the root of every native store, so a person with `ls` and a
//! text viewer can tell what the folder is and find any object without Smriti.

/// The NAMASTE declaration of the store: its file name is `0=` and its value.
pub const STORE_DECLARATION: &str = "smriti_store_1";
/// The NAMASTE declaration of one object root.
pub const OBJECT_DECLARATION: &str = "smriti_object_1";
/// The file that names the storage layout, as OCFL storage roots do.
pub const LAYOUT_FILE: &str = "ocfl_layout.json";
/// The layout extension's name.
pub const LAYOUT_EXTENSION: &str = "0004-hashed-n-tuple-storage-layout";
/// The human-readable spec, kept in every store.
pub const SPEC_FILE: &str = "smriti_store_1.md";

/// The content of [`LAYOUT_FILE`].
pub const LAYOUT_JSON: &str = r#"{
  "extension": "0004-hashed-n-tuple-storage-layout",
  "description": "Hashed Truncated N-tuple Trees"
}
"#;

/// The content of the extension's `config.json`: sha256, three tuples of three digits.
pub const LAYOUT_CONFIG_JSON: &str = r#"{
  "extensionName": "0004-hashed-n-tuple-storage-layout",
  "digestAlgorithm": "sha256",
  "tupleSize": 3,
  "numberOfTuples": 3,
  "shortObjectRoot": false
}
"#;

/// The content of [`SPEC_FILE`].
pub const SPEC_TEXT: &str = "# Smriti store, version 1

This folder is a Smriti store. Every file in it was written once and is never changed.

## Finding an object

An object is named by the SHA-256 of its whole file, written as 64 lowercase hexadecimal
digits: its identifier. Its folder follows the OCFL storage layout extension
0004-hashed-n-tuple-storage-layout with sha256, tuple size 3 and 3 tuples (see
`ocfl_layout.json` and `extensions/0004-hashed-n-tuple-storage-layout/config.json`):

1. Take the SHA-256 of the identifier text itself: `printf %s IDENTIFIER | sha256sum`.
2. The object's folder is `AAA/BBB/CCC/FULL`, where AAA, BBB and CCC are the first nine digits
   of that second hash in groups of three, and FULL is the whole second hash.

The objects are not OCFL objects (they have no inventory.json), so the store does not declare
itself an OCFL storage root.

## One object's folder

- `0=smriti_object_1`: the declaration `smriti_object_1`.
- `content`: the bytes, exactly as received; `sha256sum content` prints the identifier.
- `manifest.txt`: one fact per line: `id`, `size`, `origin`, `derived-from`,
  `foreign METHOD VALUE` (a sender's own hash, by its own method) and `name`. Text is
  percent-encoded, so each value is one word.
- `manifest.txt.sha256`: `HASH  manifest.txt`, readable by `sha256sum -c`. It is written last:
  an object without it is unfinished and is not counted.

## Rules

- A file is created once and never replaced. A corrected object is a new object whose manifest
  names the old one in `derived-from`.
- Removals, corrections and links are decisions recorded in the journal, which travels with the
  store.
";
