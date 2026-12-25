# smriti-cli

The `smriti` program: one binary that adopts a tree, adds files, checks copies, shows records,
records a person's approval of a removal, rebuilds the index from the places' files, and runs as
the daemon. It drives `smriti-engine`; every decision is the core's.

It answers to `smriti` and to its short name `smr`. It reads its command line as established
tools do: `-h`/`--help` on every command and `smr help <command>`, `-V`/`--version`, a
suggestion for a mistyped command, `--` to end the options, colour only on a terminal and never
with `NO_COLOR` (`--color auto|always|never`), usage errors with exit code 2, and
`smr completions <shell>` for bash, zsh, fish, elvish and PowerShell.

Built static for Linux (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`) and for
Windows. A worked example with real output is in the repository's README, under "Use it".

## Configuration

One TOML file; `smriti init <file>` writes a commented example with new UUIDs. Relative paths
are read from the file's own folder. The file is found by `--config <file>`, else
`$SMRITI_CONFIG`, else `smriti.toml`.

| Key | Meaning |
|---|---|
| `home` | the engine's own folder: run counter, index file, lock |
| `writer` | the engine's UUID; its journal records carry it |
| `[adopt]` | `manifest_suffix`, `foreign_digest_method`, `foreign_digest_pointer`, `whole_digest_pointer`, `skipped_folders` |
| `[settings]` | any of the core's settings (`copies_target`, `count_level`, `removal_devices_min`, `removal_other_sites_min`, `check_lead_ms`, `scan_idle_ms`, …); left out, the core's default |
| `[[place]]` | `name`, `root`, `id` (UUID), `site`, `device`, `volume`, `can_hold` (true), `offline_only` (false), `check_age_days` (30) |

Site, device and volume names become domain nodes by a hash of level and name, the same in
every run. A device named at two sites, or a volume on two devices, is refused.

## Commands

| Command | Does |
|---|---|
| `init <file>` | writes the example; never over a file |
| `verify` | reads the file and checks the settings with the core's own check |
| `adopt <tree>` | keeps every data file of `<tree>/<source>/<group>/<file>`; the tree is never written |
| `add <file>...` | keeps the files, each named by its SHA-256 |
| `status [--json]` | objects, copies by state, places, verified copies by site and device, objects below target, the copy checked longest ago, the loss-risk number |
| `check [--all] [--json]` | due checks and repairs until idle; `--all` reads every copy once |
| `show <id or file> [--json]` | one object's record and copies |
| `remove <id> --place <name> --approve` | records the approval; the proof rule decides |
| `rebuild-index` | rebuilds the index from every place's files and compares it with the live file |
| `conflicts [--json]` | journal conflicts, sorted by id: kind, whether it stops opening, the recommended command |
| `conflicts show <id> [--json]` | one conflict's readings side by side, and every allowed choice with what it does and its command |
| `resolve <id> --keep <place> \| --both \| --new-writer \| --defer \| --restore-from <folder> --by <name> [--note <text>] [--at <ms>] [--preview]` | previews or carries out one choice; `--at` fixes the recorded moment so the same decision writes the same bytes |
| `run` | the daemon: run until idle, sleep to the next deadline, repeat; SIGTERM or Ctrl-C stops it cleanly |

`status` and `show` read the places' journals and write nothing. The commands that write hold a
lock file in the home folder, so one program at a time works on one archive; stop the daemon
before `add` or `adopt`. The lock records host and pid; on Linux a lock left by a process of this host that is no longer
running is taken over, and the program says so. Elsewhere such a lock is removed by hand.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | done |
| 1 | the configuration, or a file named, cannot be used |
| 2 | usage: unknown command or option, missing argument |
| 3 | a removal was not carried out: the proof rule refused it for now; the approval waits |
| 4 | done, and problems found: damaged or missing copies, objects below target, files not kept |
| 5 | the rebuilt index differs from the live index file, or there is none |
| 6 | the core's settings are not valid |
| 7 | a place cannot be opened, or its folder is another place |
| 8 | storage: the layout, a journal or the home folder cannot be read or written |
| 9 | the places' journals disagree; the merge stopped for a person (`smriti conflicts`) |
| 10 | internal: the archive refused a command it had to take; a bug, to report |
| 11 | another smriti program holds the home folder |
| 12 | a conflict choice not allowed for that kind (the allowed ones are named) |
| 13 | no open conflict has that id |
| 14 | keeping both readings does not fit: a reading adds more than corrections |
| 15 | the place chosen has no sound reading of the record |
| 16 | the folder to restore from has no sound reading, or is not a place |
| 17 | the conflict was resolved before with another choice |
| 18 | a label change the archive refuses |

Every engine error falls in exactly one class by an exhaustive match; nothing panics. The same
archive gives the same output bytes: no wall-clock reading is printed, lists are sorted.

## Dependencies

| Crate | Licence | Why |
|---|---|---|
| `smriti-core`, `smriti-store`, `smriti-layout`, `smriti-engine` | MIT | the archive |
| `serde`, `toml` | MIT OR Apache-2.0 | reads the configuration |
| `serde_json` | MIT OR Apache-2.0 | `--json` output |
| `ctrlc` (with `termination`) | MIT OR Apache-2.0 | SIGTERM, SIGINT and Ctrl-C stop the daemon, with no unsafe code of our own |
