//! The argument grammar of the chart and reshape commands (S-85).
//!
//! Required parameters come first, by position or by name; optional ones
//! follow, by name only (`by=store,model`). A list is one comma-separated
//! token. [`bind`] checks the grammar; the builders check columns and
//! aggregators.

use super::{Arg, ExError, Signature, split_args_named};

/// The largest `top=`: a chart with more series is unreadable.
pub(crate) const TOP_MAX: u32 = 50;

/// The values bound to each parameter of one command line.
#[derive(Debug, Default)]
pub(crate) struct Bound {
    /// Parameter name → its items: one for a single value, any for a list.
    values: Vec<(&'static str, Vec<String>)>,
}

impl Bound {
    /// The value of the single-value parameter `name`, when given.
    pub(crate) fn one(&self, name: &str) -> Option<&str> {
        self.list(name).first().map(String::as_str)
    }

    /// The items of the list parameter `name`; empty when not given.
    pub(crate) fn list(&self, name: &str) -> &[String] {
        self.values.iter().find(|(n, _)| *n == name).map_or(&[], |(_, v)| v)
    }

    /// The number `name` holds. [`bind`] has checked it.
    pub(crate) fn number(&self, name: &str) -> Option<u32> {
        self.one(name).and_then(|v| v.parse().ok())
    }

    fn has(&self, name: &str) -> bool {
        self.values.iter().any(|(n, _)| *n == name)
    }
}

/// Binds `rest` to `sig`'s parameters. `positional` names the entries of
/// `sig.args`, in order; every one of them is required.
pub(crate) fn bind(
    sig: &Signature,
    positional: &[&'static str],
    rest: &str,
) -> Result<Bound, ExError> {
    let bound = bind_partial(sig, positional, rest)?;
    match positional.iter().find(|p| !bound.has(p)) {
        Some(p) => Err(err(sig, format!("missing {p}"))),
        None => Ok(bound),
    }
}

/// [`bind`] without the check for missing positional parameters: for a line
/// the user is still typing.
pub(crate) fn bind_partial(
    sig: &Signature,
    positional: &[&'static str],
    rest: &str,
) -> Result<Bound, ExError> {
    debug_assert_eq!(positional.len(), sig.args.len());
    let mut bound = Bound::default();
    let mut seen_named = false;
    for (name, value) in split_args_named(rest, sig.usage)? {
        let (param, kind) = match name {
            Some(n) => {
                seen_named = true;
                param(sig, positional, &n).ok_or_else(|| {
                    err(sig, format!("unknown argument {n}= (quote a column name that contains =)"))
                })?
            }
            None if seen_named => {
                return Err(err(sig, format!("positional argument after a named one: {value}")));
            }
            None => {
                let next = positional.iter().zip(sig.args).find(|(p, _)| !bound.has(p));
                // a last `Rest` parameter takes every later positional token
                if next.is_none()
                    && let (Some(p), Some(Arg::Rest(_))) = (positional.last(), sig.args.last())
                    && let Some((_, items)) = bound.values.iter_mut().find(|(n, _)| n == p)
                {
                    items.push(value);
                    continue;
                }
                let (p, k) =
                    next.ok_or_else(|| err(sig, format!("too many arguments: {value}")))?;
                (*p, *k)
            }
        };
        if bound.has(param) {
            return Err(err(sig, format!("{param} given twice")));
        }
        if value.trim().is_empty() {
            return Err(err(sig, format!("empty {param}")));
        }
        let items = match kind {
            Arg::Columns => list_items(sig, param, &value)?,
            _ => vec![value],
        };
        bound.values.push((param, items));
    }
    if let Some(top) = bound.one("top")
        && !top.parse::<u32>().is_ok_and(|n| (1..=TOP_MAX).contains(&n))
    {
        return Err(err(sig, format!("top takes a number from 1 to {TOP_MAX}")));
    }
    Ok(bound)
}

/// The parameter `name` names: a positional one or one of `sig.named`.
fn param(sig: &Signature, positional: &[&'static str], name: &str) -> Option<(&'static str, Arg)> {
    let by_place = positional.iter().zip(sig.args).find(|(p, _)| **p == name);
    by_place.map(|(p, k)| (*p, *k)).or_else(|| sig.named.iter().find(|(n, _)| *n == name).copied())
}

/// The trimmed comma-separated items of a list value; no empty or repeated one.
fn list_items(sig: &Signature, param: &str, value: &str) -> Result<Vec<String>, ExError> {
    let mut items: Vec<String> = Vec::new();
    for item in value.split(',').map(str::trim) {
        if item.is_empty() {
            return Err(err(sig, format!("empty item in {param}")));
        }
        if items.iter().any(|i| i == item) {
            return Err(err(sig, format!("{item} listed twice in {param}")));
        }
        items.push(item.to_string());
    }
    Ok(items)
}

fn err(sig: &Signature, msg: String) -> ExError {
    ExError::Bind { msg, usage: sig.usage }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Arg::*;

    const SIG: Signature = Signature {
        names: &["t"],
        usage: ":t <x> <y,…> [agg=<agg>] [by=<col,…>] [top=<n>]",
        text: "",
        args: &[Column, Columns],
        named: &[("agg", Aggregator), ("by", Columns), ("top", Number)],
    };
    const POS: &[&str] = &["x", "y"];

    fn msg(rest: &str) -> String {
        match bind(&SIG, POS, rest) {
            Err(ExError::Bind { msg, .. }) => msg,
            other => panic!("{rest}: {other:?}"),
        }
    }

    #[test]
    fn binds_positional_then_named() {
        let b = bind(&SIG, POS, "date price,cost by=store,model top=10 agg=sum").unwrap();
        assert_eq!(b.one("x"), Some("date"));
        assert_eq!(b.list("y"), ["price", "cost"]);
        assert_eq!(b.list("by"), ["store", "model"]);
        assert_eq!(b.number("top"), Some(10));
        assert_eq!(b.one("agg"), Some("sum"));
    }

    #[test]
    fn a_required_parameter_can_be_named() {
        let b = bind(&SIG, POS, "y=price x=date").unwrap();
        assert_eq!((b.one("x"), b.list("y")), (Some("date"), &["price".to_string()][..]));
    }

    #[test]
    fn each_rule_has_its_error_text() {
        assert_eq!(
            msg("d p tpo=10"),
            "unknown argument tpo= (quote a column name that contains =)"
        );
        assert_eq!(msg("d by=s p"), "positional argument after a named one: p");
        assert_eq!(msg("d p cost"), "too many arguments: cost");
        assert_eq!(msg("d p by=a by=b"), "by given twice");
        assert_eq!(msg("d p agg="), "empty agg");
        assert_eq!(msg("d p by=a,,b"), "empty item in by");
        assert_eq!(msg("d amt,amt"), "amt listed twice in y");
        assert_eq!(msg("d"), "missing y");
        assert_eq!(msg("d p top=0"), "top takes a number from 1 to 50");
        assert_eq!(msg("d p top=51"), "top takes a number from 1 to 50");
        assert_eq!(msg("d p top=x"), "top takes a number from 1 to 50");
    }

    #[test]
    fn a_rest_parameter_takes_every_positional_token() {
        const REST: Signature = Signature {
            names: &["r"],
            usage: ":r <agg> … [by=<col,…>]",
            text: "",
            args: &[Rest(&Aggregator)],
            named: &[("by", Columns)],
        };
        let b = bind(&REST, &["aggs"], "sum cumsum p5 by=a,b").unwrap();
        assert_eq!(b.list("aggs"), ["sum", "cumsum", "p5"]);
        assert_eq!(b.list("by"), ["a", "b"]);
        assert!(bind(&REST, &["aggs"], "by=a").is_err());
    }

    #[test]
    fn rules_apply_token_by_token() {
        // the positional `price` after `by=` fails before `cost` counts
        assert_eq!(msg("date by=s price cost"), "positional argument after a named one: price");
    }

    #[test]
    fn a_quoted_name_is_a_column() {
        let b = bind(&SIG, POS, r#"d "by=x""#).unwrap();
        assert_eq!(b.list("y"), ["by=x"]);
    }

    #[test]
    fn quoted_list_items_keep_their_spaces() {
        let b = bind(&SIG, POS, r#"d y="eating out",transport"#).unwrap();
        assert_eq!(b.list("y"), ["eating out", "transport"]);
        let b = bind(&SIG, POS, "d y=a,\\ b").unwrap();
        assert_eq!(b.list("y"), ["a", "b"]);
    }

    #[test]
    fn the_error_shows_the_usage_on_one_line() {
        let e = bind(&SIG, POS, "d").unwrap_err().to_string();
        assert_eq!(e, "missing y (usage: :t <x> <y,…> [agg=<agg>] [by=<col,…>] [top=<n>])");
    }

    #[test]
    fn partial_binding_skips_missing_parameters() {
        assert!(bind_partial(&SIG, POS, "d").is_ok());
        assert!(bind_partial(&SIG, POS, "d p q").is_err());
    }
}
