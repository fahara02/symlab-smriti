//! Just enough XML for an object store's answers: the text of named elements, in order, with
//! the five predefined entities decoded. The answers are small and flat; nothing is nested
//! beyond one known parent, so no general parser is needed.

/// The text of every `<name>…</name>` in `xml`, in order.
pub fn texts<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = rest.get(start.saturating_add(open.len())..).unwrap_or("");
        let Some(end) = after.find(&close) else {
            break;
        };
        found.push(after.get(..end).unwrap_or(""));
        rest = after.get(end.saturating_add(close.len())..).unwrap_or("");
    }
    found
}

/// The text of the first `<name>`, decoded.
pub fn first(xml: &str, name: &str) -> Option<String> {
    texts(xml, name).first().map(|text| decode(text))
}

/// Decodes `&amp; &lt; &gt; &quot; &apos;`.
pub fn decode(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_in_order() {
        let xml = "<R><Contents><Key>a&amp;b</Key><Size>3</Size></Contents>\
                   <Contents><Key>c</Key><Size>4</Size></Contents><Bad></R>";
        let blocks = texts(xml, "Contents");
        assert_eq!(blocks.len(), 2);
        assert_eq!(first(blocks[0], "Key").as_deref(), Some("a&b"));
        assert_eq!(first(blocks[1], "Size").as_deref(), Some("4"));
        assert!(texts(xml, "Bad").is_empty());
        assert_eq!(first(xml, "Missing"), None);
    }
}
