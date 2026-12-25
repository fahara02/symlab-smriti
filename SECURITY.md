# Security Policy

## Supported versions

| Version | Supported |
| ------- | --------- |
| 1.0.x   | :white_check_mark: fixes go into the next 1.0.x |

## Reporting a vulnerability

Please report security issues privately through
[GitHub Security Advisories](https://github.com/fahara02/symlab-smriti/security/advisories/new)
rather than opening a public issue.

Include:

- the affected crate and version, operating system, file system and Rust version,
- a minimal reproduction: the settings and the sequence of commands and answers, a simulator seed
  (`SMRITI_SEED=n`), or an invented tree from `smriti_layout::generator`,
- the expected and observed behaviour, and
- the possible impact, such as a lost or replaced file, a receipt without a durable copy, a removal
  without proof, a panic, or memory past its limit.

Do not send real archive files. An invented tree shows a fault just as well.

Reports are acknowledged as soon as possible and coordinated disclosure is preferred. Security
fixes are noted in the changelog without exploit details before a fix is available.

## What the code does and does not do

- `smriti-core` has no clock, input or output, network or `unsafe` code, and depends on nothing
  outside `std`.
- `smriti-store` writes create-only: no operation replaces an existing file. It has no `unsafe` of
  its own; Linux system calls go through `rustix`.
- `smriti-layout` reads an adopted tree for reading only, follows no links, and bounds what it holds
  in memory per folder.
- There is no encryption yet. Files are stored as given; protect places with the operating system's
  own access control and disk encryption.
- The SHA-256 identity detects damage; it is not a signature and does not prove who wrote a file.
