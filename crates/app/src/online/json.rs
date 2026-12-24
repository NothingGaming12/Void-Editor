//! Just enough JSON to read the community site's lists: strict, and bounded
//! in depth. The text comes from the network, so anything odd is an error.

/// One JSON value.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

/// Lists and objects inside each other.
const MAX_DEPTH: usize = 8;

impl Json {
    /// The value called `key` of an object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        let Json::Object(fields) = self else { return None };
        fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        if let Some(Json::Text(s)) = self.get(key) { Some(s) } else { None }
    }

    /// A whole number from 0 up to where `f64` stops being exact.
    pub fn whole(&self, key: &str) -> Option<u64> {
        match self.get(key) {
            Some(Json::Number(n)) if n.fract() == 0.0 && (0.0..9e15).contains(n) => Some(*n as u64),
            _ => None,
        }
    }
}

/// `text` as one value with nothing after it.
pub fn parse(text: &str) -> Option<Json> {
    let mut p = Parser { rest: text };
    let v = p.value(0)?;
    p.space();
    p.rest.is_empty().then_some(v)
}

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\t', '\n', '\r']);
    }

    /// Skip `token` if it is next.
    fn eat(&mut self, token: &str) -> bool {
        self.space();
        self.rest.strip_prefix(token).map(|r| self.rest = r).is_some()
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.space();
        match self.rest.chars().next()? {
            '"' => self.string().map(Json::Text),
            '[' => {
                let mut list = vec![];
                self.members("[", "]", |p| {
                    list.push(p.value(depth + 1)?);
                    Some(())
                })?;
                Some(Json::List(list))
            }
            '{' => {
                let mut fields = vec![];
                self.members("{", "}", |p| {
                    p.space();
                    let key = p.string()?;
                    if !p.eat(":") {
                        return None;
                    }
                    fields.push((key, p.value(depth + 1)?));
                    Some(())
                })?;
                Some(Json::Object(fields))
            }
            _ if self.eat("null") => Some(Json::Null),
            _ if self.eat("true") => Some(Json::Bool(true)),
            _ if self.eat("false") => Some(Json::Bool(false)),
            _ => {
                let end = self.rest.find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'));
                let (number, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
                let n: f64 = number.parse().ok()?;
                self.rest = rest;
                n.is_finite().then_some(Json::Number(n))
            }
        }
    }

    /// Everything between `open` and `close`, one `member` per comma.
    fn members(&mut self, open: &str, close: &str, mut member: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        self.eat(open);
        if self.eat(close) {
            return Some(());
        }
        loop {
            member(self)?;
            if self.eat(close) {
                return Some(());
            }
            if !self.eat(",") {
                return None;
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        self.rest = self.rest.strip_prefix('"')?;
        let mut out = String::new();
        loop {
            let at = self.rest.find(|c: char| c == '"' || c == '\\' || c < ' ')?;
            out.push_str(&self.rest[..at]);
            let mut after = self.rest[at..].chars();
            let what = after.next()?;
            self.rest = after.as_str();
            match what {
                '"' => return Some(out),
                '\\' => {
                    let mut after = self.rest.chars();
                    let c = after.next()?;
                    self.rest = after.as_str();
                    out.push(match c {
                        '"' | '\\' | '/' => c,
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'u' => self.unicode()?,
                        _ => return None,
                    });
                }
                _ => return None,
            }
        }
    }

    /// The character after `\u`, which may take two halves.
    fn unicode(&mut self) -> Option<char> {
        let mut half = || {
            let hex = self.rest.get(..4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            self.rest = &self.rest[4..];
            u32::from_str_radix(hex, 16).ok()
        };
        let first = half()?;
        if !(0xd800..0xdc00).contains(&first) {
            return char::from_u32(first);
        }
        self.rest = self.rest.strip_prefix("\\u")?;
        let hex = self.rest.get(..4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let second = u32::from_str_radix(hex, 16).ok().filter(|s| (0xdc00..0xe000).contains(s))?;
        self.rest = &self.rest[4..];
        char::from_u32(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_site_sends() {
        let j = parse(r#" {"items":[{"id":"a\"b\\\u00e9\ud83c\udf0a","size":12,"x":-1.5e2,"n":null}],"more":false} "#);
        let j = j.unwrap();
        let Some(Json::List(items)) = j.get("items") else { panic!() };
        assert_eq!((items[0].text("id"), items[0].whole("size")), (Some("a\"b\\é🌊"), Some(12)));
        assert_eq!((items[0].whole("x"), items[0].get("n")), (None, Some(&Json::Null)));
        assert_eq!(j.get("more"), Some(&Json::Bool(false)));
        assert_eq!((parse("[]"), parse("{}")), (Some(Json::List(vec![])), Some(Json::Object(vec![]))));
    }

    #[test]
    fn refuses_anything_else() {
        let deep = "[".repeat(100_000);
        for bad in [
            "",
            "<html>",
            "{",
            "[1",
            "[1,]",
            "[1 2]",
            "{\"a\"}",
            "{\"a\":}",
            "{a:1}",
            "\"a",
            "\"\n\"",
            "\"\\x\"",
            "\"\\u12\"",
            "\"\\ud800\"",
            "\"\\ud800\\u0041\"",
            "\"\\udc00\"",
            "\"\\u+123\"",
            "1 2",
            "nul",
            "NaN",
            "1e999",
            "--1",
            &deep,
        ] {
            assert_eq!(parse(bad), None, "{}", &bad[..bad.len().min(20)]);
        }
    }
}
