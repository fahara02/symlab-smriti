//! The bearer token: read from a file the operator made, never from a command line or the
//! environment, never shown, compared in constant time.

use std::fmt;
use std::fs;
use std::path::Path;

use crate::config::StartError;

/// The fewest bytes a token has.
const TOKEN_BYTES_MIN: usize = 32;

/// The token every request must carry.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(Vec<u8>);

impl fmt::Debug for Token {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Token(hidden)")
    }
}

impl Token {
    /// Reads the token file: at least 32 printable ASCII bytes without spaces, a trailing line
    /// end ignored. On unix the file must not be readable by group or others.
    pub fn read(path: &Path) -> Result<Token, StartError> {
        let bad = |reason: &'static str| StartError::Token {
            path: path.to_path_buf(),
            reason,
        };
        let metadata = fs::metadata(path).map_err(|_| bad("cannot be read"))?;
        if !private(&metadata) {
            return Err(bad("can be read by group or others; make it 0600"));
        }
        let bytes = fs::read(path).map_err(|_| bad("cannot be read"))?;
        let mut text: &[u8] = &bytes;
        if let Some(rest) = text.strip_suffix(b"\n") {
            text = rest.strip_suffix(b"\r").unwrap_or(rest);
        }
        if text.len() < TOKEN_BYTES_MIN {
            return Err(bad("is shorter than 32 bytes"));
        }
        if !text.iter().all(|byte| (0x21..=0x7e).contains(byte)) {
            return Err(bad("holds a byte that is not printable ASCII"));
        }
        Ok(Token(text.to_vec()))
    }

    /// True when the `Authorization` header's value carries this token. The comparison takes
    /// the same time wherever the first difference is.
    pub fn admits(&self, header: Option<&str>) -> bool {
        let Some(given) = header.and_then(|value| value.strip_prefix("Bearer ")) else {
            return false;
        };
        let given = given.trim().as_bytes();
        if given.len() != self.0.len() {
            return false;
        }
        let difference = self
            .0
            .iter()
            .zip(given)
            .fold(0_u8, |seen, (mine, theirs)| seen | (mine ^ theirs));
        difference == 0
    }
}

/// True when only the owner may read the file.
#[cfg(unix)]
fn private(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o077 == 0
}

/// Other systems: the folder's own access rules apply.
#[cfg(not(unix))]
fn private(_metadata: &fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-API-004
    #[test]
    fn only_the_exact_token_is_admitted() {
        let token = Token(b"0123456789abcdef0123456789abcdef".to_vec());
        assert!(token.admits(Some("Bearer 0123456789abcdef0123456789abcdef")));
        assert!(!token.admits(Some("Bearer 0123456789abcdef0123456789abcdeF")));
        assert!(!token.admits(Some("Bearer short")));
        assert!(!token.admits(Some("0123456789abcdef0123456789abcdef")));
        assert!(!token.admits(None));
        assert_eq!(format!("{token:?}"), "Token(hidden)");
    }
}
