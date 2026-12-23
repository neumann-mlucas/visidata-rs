//! Memos (S-101; VisiData memo-cell): values the user named, which SQL
//! expressions read by that name.

use polars::prelude::{AnyValue, DataType, NamedFrom, Series};

/// The memos, in the order they were first stored. Each value has an SQL
/// literal ([`crate::sqlexpr::literal`]).
#[derive(Default)]
pub struct Memos(Vec<(String, AnyValue<'static>)>);

impl Memos {
    pub fn iter(&self) -> impl Iterator<Item = (&str, &AnyValue<'static>)> {
        self.0.iter().map(|(n, v)| (n.as_str(), v))
    }

    pub fn get(&self, name: &str) -> Option<&AnyValue<'static>> {
        self.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    /// Store `value` as `name`, in place of a memo of that name.
    pub fn set(&mut self, name: &str, value: &AnyValue) -> Result<(), String> {
        if name.is_empty() {
            return Err("a memo needs a name".into());
        }
        if crate::sqlexpr::literal(value).is_none() {
            return Err(format!("a memo can't hold a value of type {}", value.dtype()));
        }
        let value = value.clone().into_static();
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some((_, v)) => *v = value,
            None => self.0.push((name.into(), value)),
        }
        Ok(())
    }

    /// Set the memo `name` from typed text, empty = null. A text memo stays
    /// text (`007`); any other takes the type the text looks like.
    pub fn set_text(&mut self, name: &str, text: &str) -> Result<(), String> {
        let is_text = self.get(name).is_some_and(|v| v.dtype() == DataType::String);
        let value = match (text.is_empty(), is_text) {
            (true, _) => AnyValue::Null,
            (false, true) => AnyValue::StringOwned(text.into()),
            (false, false) => typed(text),
        };
        self.set(name, &value)
    }

    pub fn rename(&mut self, name: &str, to: &str) -> Result<(), String> {
        if to.is_empty() {
            return Err("a memo needs a name".into());
        }
        if to != name && self.get(to).is_some() {
            return Err(format!("a memo named {to} exists"));
        }
        if let Some((n, _)) = self.0.iter_mut().find(|(n, _)| n == name) {
            *n = to.into();
        }
        Ok(())
    }

    pub fn remove(&mut self, name: &str) {
        self.0.retain(|(n, _)| n != name);
    }
}

/// `text` as the number, boolean, date or time stamp it looks like, by the
/// rules of a csv file; else text.
fn typed(text: &str) -> AnyValue<'static> {
    let s = Series::new("v".into(), [text]);
    let guess = s.str().ok().and_then(crate::reader::inferred_type);
    let value = match guess {
        Some(DataType::Boolean) => return AnyValue::Boolean(text.eq_ignore_ascii_case("true")),
        Some(t) if t != DataType::String => {
            let cast = s.cast(&t).ok();
            cast.and_then(|s| s.get(0).ok().map(AnyValue::into_static))
        }
        _ => crate::reader::iso_value(text),
    };
    value.filter(|v| !v.is_null()).unwrap_or_else(|| AnyValue::StringOwned(text.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_takes_the_type_it_looks_like() {
        let shown = |t: &str| typed(t).dtype().to_string();
        for (text, dtype) in [
            ("5", "i64"),
            ("-1.5", "f64"),
            ("TRUE", "bool"),
            ("2024-01-02", "date"),
            ("2024-01-02 03:04:05", "datetime[μs]"),
            ("a 5", "str"),
        ] {
            assert_eq!(shown(text), dtype, "{text}");
        }
        let mut m = Memos::default();
        m.set("zip", &AnyValue::String("007")).unwrap();
        m.set_text("zip", "010").unwrap();
        assert_eq!(m.get("zip"), Some(&AnyValue::StringOwned("010".into())));
        m.set_text("zip", "").unwrap();
        assert_eq!(m.get("zip"), Some(&AnyValue::Null));
    }
}
