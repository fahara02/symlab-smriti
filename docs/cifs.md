# The folder place on CIFS (SMB 3.0)

Measured on 2026-12-25 by `scripts/cifs-test.sh` in a privileged container on the build
machine (Linux 7.0 kernel client, Samba 4.17 server in the same container, share mounted with
`vers=3.0`, the default `cache=strict`, `actimeo=1`). Two runs: the folder place's whole test
file (`folder_contract.rs`) with the place on the mount, and `cifs_semantics.rs`, which uses
one folder through its local path on the server and through the mount **at the same time**, as
it runs in the field.

## What holds

| Semantic | On CIFS | Seen |
|---|---|---|
| Create-only (contract `create_only`) | holds | an existing name answers `Exists`, the original unchanged |
| Read-back after write (`read_back`) | holds | receipt hash equals the bytes read by the final name; `ReadBack::AfterCacheDropAdvice` |
| Crash at every step (`crash_points`) | holds | absent before the final name, whole after it |
| Failed fsync (`fsync_failure`) | holds | no receipt, no file left |
| Holds and removal in one instance (`hold_and_remove`, `hold_unknown_after_restart`) | holds | |
| Listing (`listing`) | holds | ordered, complete, stoppable |
| Reflink (`clone_or_refuse`) | refused | `CloneRefused`, nothing left; never a copy |
| `O_EXCL` create of an existing name | holds | `EEXIST` |
| No-replace rename | holds | the probe finds `renameat2(RENAME_NOREPLACE)`; receipts say `RenameNoReplace` |
| `link()` onto an existing name / to a new name | holds / works | `EEXIST` / made (the fallback would also work) |
| fsync of a file, of a folder | both succeed | see the limits below |
| fsync cost (probe, 4 KiB writes) | 2.8 ms min, 3.7 ms median, 5.2 ms max | |
| Written locally, read at once through the mount | holds | same bytes |
| An existing name is never replaced from the other view | holds | `Exists` both ways, the original's bytes kept |
| 40 races creating one name from both views at once | holds | exactly one winner each time, its bytes never replaced |
| Listings through both views | agree | 42 keys, same order and sizes |
| A hold made through one view stops a removal through the other | **does not hold** | the removal through the mount succeeded (`Removed::Done`) |

## What does not hold, and what to do

1. **Holds do not cross views or processes.** A hold lives in one running `FolderPlace`
   instance (by design: a duration on the holder's monotonic clock). Two instances on one
   folder, one through the local path and one through the mount, do not see each other's holds.
   This is not CIFS-specific; CIFS makes it easy to do by accident. **Workaround:** run one
   engine (one instance) per place, on one machine, and give every other reader a read-only
   path; removals are already decided only by that engine's core. A lock file that makes a
   second instance refuse with a typed error is not built yet.
2. **A folder fsync on CIFS proves less than on a local file system.** It returns success; the
   kernel client has no folder flush to send, and the server's own durability decides whether
   a new name survives its power loss. The receipt still reports `DirectorySync::Synced`
   because the call succeeded. **Workaround:** treat a CIFS place's receipts as "durable on the
   server as far as the server's file system and its write cache keep promises"; put the share
   on a server file system with a journal, and with the server's strict sync (`strict sync =
   yes`, Samba's default) so a client fsync is passed on.
3. **The read-back may be served by the server's page cache.** The cache-drop advice works on
   the client; the server may still answer from its memory. As on a local disk, the medium is
   proved by the first scheduled check, not by the receipt.
4. **Reflink is refused** (`CloneRefusal::NotSupported`): views are not built on a CIFS place;
   nothing is copied instead.

`actimeo=1` and `cache=strict` were the defaults here; with longer attribute caching a name
created from the server side could be seen late through the mount (never wrong bytes: create-
only and the read-back hash still hold). Mount with `actimeo=1` or less when both views are used.
