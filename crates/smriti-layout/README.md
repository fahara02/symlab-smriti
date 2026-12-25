# smriti-layout

Where objects, manifests and declarations lie on a place: a native layout for stores Smriti
writes, and an adopted layout for a tree that already exists.

## Native layout

Object folders follow OCFL storage extension 0004 (hashed n-tuple, sha256, 3 tuples of 3).
An object's identifier is the lowercase hex of the SHA-256 of its whole file; its folder is
`aaa/bbb/ccc/<sha256 of the identifier>`. The objects are not OCFL objects (no
`inventory.json`), so the store does not declare itself an OCFL root.

```text
0=smriti_store_1                       declaration (NAMASTE)
ocfl_layout.json                       names the layout extension
extensions/0004-hashed-n-tuple-storage-layout/config.json
smriti_store_1.md                      the spec, for a person with a text viewer
3c0/ff4/240/3c0ff424…/
  0=smriti_object_1
  content                              the bytes; sha256sum prints the identifier
  manifest.txt                         one fact per line, canonical, percent-encoded
  manifest.txt.sha256                  written last: the commit point (sha256sum -c reads it)
```

- `native::init(place)` writes the declarations and spec, create-only.
- `native::put_object(place, &manifest, source)` writes bytes, declaration, manifest, then the
  sidecar. Repeating it is harmless; a manifest with other facts is `LayoutError::Mismatch`.
  Bytes that do not hash to the manifest's id give `IdentityMismatch` and leave the folder
  unfinished (no sidecar), which readers report and never count.
- `native::read_object(place, &id)` → `Committed(manifest)`, `Unfinished` or `Absent`.
- `native::listing::write_native_listing(place, out)` rebuilds the list of objects from the files
  alone, streamed, the same bytes every run.

## Adopted layout

`adopted::adopt(root, &config, checker, visit)` reads `<root>/<source>/<group>/<file>`, each file
with a JSON manifest beside it named `<file><suffix>`. It never moves, renames or writes
anything: files are only opened for reading.

- **Identity** is the SHA-256 of the whole file, computed here. A whole-file hash stated by the
  manifest (`whole_digest_pointer`) is compared: `matches`, `differs` or `not-stated`.
- **The sender's own hash** (`foreign_digest_pointer`) is kept as a `ForeignDigest` under the
  configured method name, and checked only when a `ForeignDigestChecker` for that method is
  given.
- `_incoming/`, `_journal/`, `_status/` and `_bin/` (configurable) are skipped as data. Files
  outside a group, folders inside a group, links (never followed), special files, non-UTF-8 names
  and unreadable files are reported as skipped; a manifest without its file as an orphan.
- **Memory** holds one folder's names per level (root, source, group), sorted, each bounded by
  `entries_per_folder_max` (default 64,000); a larger folder is refused.
- `adopted::listing::write_adopted_listing(root, &config, checker, out)` writes one line per
  thing found, the same bytes on every run and every copy of the tree.

## Generator

`generator::generate_tree(root, &TreeSpec { seed, files, sources, group_files_max, anomalies })`
writes an invented tree: sizes from a seeded distribution (16 B to 16 KiB, one file in 2,000 of
256 to 512 KiB), a JSON manifest beside each file, the four non-data folders, and on request one
of each anomaly (missing manifest, wrong stated hash, wrong sender hash, manifest not JSON,
orphan manifest, strays). `InventedChecker` checks the invented sender method (SHA-256 after a
16-byte header).

## Measured

On the build box (Linux x86-64, Docker, 2 CPUs, ext4), release build:

| Tree | Bytes | Adoption | Peak resident memory of the adopting process |
|---|---|---|---|
| empty (baseline: test harness alone) | 0 | 0 ms | 2,696 KiB |
| 100,000 files in 4,838 groups, with manifests | 269,704,050 | 17.5 s cold, 5.0 s warm | 2,884 KiB and 2,932 KiB (two runs) |

The two listings of the 100,000-file tree were byte-identical. Not yet measured on the aarch64
box.

## Dependencies

| Crate | Version | Licence | Why |
|---|---|---|---|
| `smriti-store` | path | MIT | places, keys, SHA-256 |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | reads the adopted tree's own JSON manifests, whose shape this crate does not define |

## Use it

```toml
[dependencies]
smriti-layout = "1"
```

API documentation: <https://docs.rs/smriti-layout>. Part of Symlab Smriti, an archive engine that keeps files
safe for decades across places that each fail: <https://github.com/fahara02/symlab-smriti>.

**Not certified; no claim of compliance with any standard.** MIT licence.
