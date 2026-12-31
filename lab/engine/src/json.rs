//! A small JSON writer: the lab sends only numbers, booleans and fixed words, so no library.

#[derive(Default)]
pub struct Json {
    out: String,
    /// True when the next value needs a comma before it.
    comma: bool,
}

impl Json {
    pub fn new() -> Json {
        Json::default()
    }

    fn separate(&mut self) {
        if self.comma {
            self.out.push(',');
        }
    }

    pub fn open_object(&mut self) -> &mut Json {
        self.separate();
        self.out.push('{');
        self.comma = false;
        self
    }

    pub fn close_object(&mut self) -> &mut Json {
        self.out.push('}');
        self.comma = true;
        self
    }

    pub fn open_list(&mut self) -> &mut Json {
        self.separate();
        self.out.push('[');
        self.comma = false;
        self
    }

    pub fn close_list(&mut self) -> &mut Json {
        self.out.push(']');
        self.comma = true;
        self
    }

    pub fn key(&mut self, key: &str) -> &mut Json {
        self.separate();
        self.quoted(key);
        self.out.push(':');
        self.comma = false;
        self
    }

    pub fn number(&mut self, value: u64) -> &mut Json {
        self.separate();
        self.out.push_str(&value.to_string());
        self.comma = true;
        self
    }

    pub fn boolean(&mut self, value: bool) -> &mut Json {
        self.separate();
        self.out.push_str(if value { "true" } else { "false" });
        self.comma = true;
        self
    }

    pub fn null(&mut self) -> &mut Json {
        self.separate();
        self.out.push_str("null");
        self.comma = true;
        self
    }

    pub fn text(&mut self, value: &str) -> &mut Json {
        self.separate();
        self.quoted(value);
        self.comma = true;
        self
    }

    fn quoted(&mut self, value: &str) {
        self.out.push('"');
        for character in value.chars() {
            match character {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                c if u32::from(c) < 0x20 => self.out.push_str(&format!("\\u{:04x}", u32::from(c))),
                c => self.out.push(c),
            }
        }
        self.out.push('"');
    }

    pub fn finish(self) -> String {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::Json;

    #[test]
    fn writes_nested_values_with_commas() {
        let mut out = Json::new();
        out.open_object();
        out.key("a").number(1);
        out.key("b").open_list();
        out.boolean(true).null().text("x\"y");
        out.close_list();
        out.close_object();
        assert_eq!(out.finish(), r#"{"a":1,"b":[true,null,"x\"y"]}"#);
    }
}
