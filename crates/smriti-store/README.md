# smriti-store

Places where copies live. One small interface with no overwrite in it, a folder place, and a
contract suite every place must pass.

## The interface

```rust
pub trait Place {
    fn id(&self) -> PlaceId;                     // the UUID written on the place
    fn now(&self) -> Mono;                       // the place's own monotonic clock
    fn put_new(&self, key: &Key, source: &mut dyn Read) -> Result<Receipt, PlaceError>;
    fn get(&self, key: &Key) -> Result<Box<dyn Read + Send>, PlaceError>;
    fn head(&self, key: &Key) -> Result<Head, PlaceError>;
    fn list(&self, prefix: &Prefix, visit: &mut dyn FnMut(Listed) -> ControlFlow<()>)
        -> Result<ListEnd, PlaceError>;
    fn hold(&self, key: &Key, duration: Duration) -> Result<HoldTicket, PlaceError>;
    fn hold_status(&self, ticket: &HoldTicket) -> Result<HoldStatus, PlaceError>;
    fn remove(&self, key: &Key, before: Mono) -> Result<Removed, PlaceError>;
    fn clone_to(&self, key: &Key, destination: &Path) -> Result<Cloned, PlaceError>;
    fn probe(&self) -> Result<Capabilities, PlaceError>;
}
```

- **`put_new`** creates a file once. On a folder: temporary file (`create_new`) → fsync → no-replace
  rename (`renameat2(RENAME_NOREPLACE)`, or `link` then `unlink` where the file system lacks it)
  → folder fsync → read back and compare SHA-256. Missing folders are made one at a time, each
  parent fsynced. An existing key is refused with `Exists { same_bytes }`. A failed fsync
  removes what was written and returns `FsyncFailed`: the content is unknown, write it again
  from the source.
- **What the read-back proves.** That the bytes reachable at the final name hash equal to the
  bytes offered, through the path a later reader takes. Before it, the place advises the system
  to drop the file's cached pages (`posix_fadvise(DONTNEED)`, Linux). The advice is not binding,
  and tmpfs has no medium at all, so the read may still come from memory. The receipt says which
  (`ReadBack::AfterCacheDropAdvice` or `ReadBack::PageCache`). It never proves the medium: the
  first scheduled check does.
- **`hold`** promises not to remove a key for a duration measured on the place's own monotonic
  clock. Holds live as long as the running instance; after a restart, earlier tickets answer
  `HoldStatus::Unknown`, never "ended". **`remove`** refuses while a hold on the key lasts, and at
  or after its deadline (a moment on the same clock). The hold table is bounded.
- **`clone_to`** makes a reflink (`FICLONE`) into a view outside the place. On any failure it
  refuses with a typed reason (`NotSupported`, `CrossDevice`, `Invalid`, `DestinationExists`,
  `DestinationInsidePlace`, `NotOnThisPlatform`, …), removes the empty destination, and never
  copies. `copy_file_range` is never used: over SMB it silently makes a full copy.
- **`list`** walks without recursion, one sorted folder per level, each bounded by
  `entries_per_folder_max` (default 64,000); a larger folder is refused.
- **`probe`** measures reflink, no-replace rename, folder fsync, cache advice and the cost of
  fsync of a 4 KiB write (min, median, max).

Everything the place touches beyond the folder is injected through `FolderSetup`: the monotonic
clock, a fault hook (`FaultHook`: crash after any step, or fail an fsync) and the instance number.

## The contract

`smriti_store::contract` holds one check per promise: `create_only`, `read_back`,
`crash_points`, `fsync_failure`, `hold_and_remove`, `hold_unknown_after_restart`,
`clone_or_refuse` and `listing`. A place's tests give a `PlaceMaker` that opens the same place
again with a given clock, fault and instance, and call each check (see
`tests/folder_contract.rs`). Set `SMRITI_TEST_ROOT` to run the folder place's tests on another
file system.

## Measured

On the build box (Linux, Docker, 2 CPUs), every test passes on tmpfs (`/dev/shm`), ext4 (a bind
mount) and overlayfs (the container's `/tmp`). Reflink was refused on all three, as expected
(no file system there shares extents). A Btrfs or XFS loop image could not be mounted (the
container has no `CAP_SYS_ADMIN`), so **the reflink success path is not yet proven**. fsync of a
4 KiB write, median of 8: ext4 1.1–2.0 ms, overlayfs 1.3–1.7 ms, tmpfs 3–5 µs. On Windows the
crate builds and passes clippy (cross-checked for `x86_64-pc-windows-gnu`), with clone refusing
`NotOnThisPlatform` and no folder fsync; its tests have not run on Windows.

## The removable volume

`RemovablePlace` is a disk carried away and brought back: a folder place underneath (the same
recipe), plus two files in its bookkeeping folder. `volume-label` (written once) gives the
volume's id, the archive it belongs to, when it was first written and its media's declared life;
`volume-manifest` lists every file with its size and SHA-256, one line appended and flushed per
write or removal. Both are versioned plain text with one byte form. `recognise(root, archive,
depth)` reads a mounted volume without writing and answers `Ours`, `Unknown`, `OtherArchive` or
`OursWithDifferences { missing, extra, changed }`. It passes the whole contract suite
(`tests/removable_volume.rs`). Reed-Solomon parity beside the files is not built.

## Not built yet

The S3-compatible place (conditional create with `If-None-Match: *`). Parity on removable
volumes. Group commit of fsyncs.

## Dependencies

| Crate | Version | Licence | Why |
|---|---|---|---|
| `sha2` | 0.11.3 | MIT OR Apache-2.0 | SHA-256 of every byte written, for receipts and read-back |
| `rustix` (Linux only) | 1.1.7 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | Safe wrappers for `renameat2(RENAME_NOREPLACE)`, `ioctl(FICLONE)` and `posix_fadvise`, so the crate has no `unsafe` of its own |

## Use it

```toml
[dependencies]
smriti-store = "1"
```

API documentation: <https://docs.rs/smriti-store>. Part of Symlab Smriti, an archive engine that keeps files
safe for decades across places that each fail: <https://github.com/fahara02/symlab-smriti>.

**Not certified; no claim of compliance with any standard.** MIT licence.
