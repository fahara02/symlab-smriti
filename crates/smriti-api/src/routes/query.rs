//! Query values of the routes: a label filter, percent-decoded.

use crate::error::ApiError;

/// A `label=key:value` query value, percent-decoded.
pub(super) fn label_pair(text: &str) -> Result<(String, String), ApiError> {
    let decoded = percent_decoded(text).ok_or_else(|| ApiError::field("label", "key:value"))?;
    let (key, value) = decoded
        .split_once(':')
        .filter(|(key, value)| !key.is_empty() && !value.is_empty())
        .ok_or_else(|| ApiError::field("label", "key:value"))?;
    Ok((key.to_owned(), value.to_owned()))
}

/// A query value with its `%XX` escapes and `+` decoded; `None` when not UTF-8 or malformed.
fn percent_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        match byte {
            b'%' => {
                let high = char::from(rest.next()?).to_digit(16)?;
                let low = char::from(rest.next()?).to_digit(16)?;
                bytes.push(u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()?);
            }
            b'+' => bytes.push(b' '),
            other => bytes.push(other),
        }
    }
    String::from_utf8(bytes).ok()
}
