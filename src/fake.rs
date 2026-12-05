//! Fake data (S-70): the generator names, seeds and locales that
//! `setcol-fake`, `:fake-mask` and `vd.fake` share. The generators need the
//! cargo feature `fake`; without it every call reports how to get it.

use polars::prelude::*;

/// The generator names, as `setcol-fake` and `vd.fake` take them.
pub const KINDS: &[&str] = &[
    "name",
    "first_name",
    "last_name",
    "email",
    "phone",
    "address",
    "city",
    "country",
    "company",
    "job",
    "word",
    "sentence",
    "uuid",
    "ipv4",
    "date",
    "int",
    "float",
];

/// The locales option `fake_locale` takes (fake-rs's).
pub const LOCALES: &[&str] = &[
    "en", "fr_fr", "de_de", "it_it", "nl_nl", "pt_br", "pt_pt", "ja_jp", "zh_cn", "zh_tw", "ar_sa",
    "tr_tr", "fa_ir", "cy_gb",
];

/// [`mask`]: draws for a value before a taken fake gets a number suffix.
pub const DRAWS: usize = 20;

/// The error every generator returns in a build without the feature.
pub const NO_FEATURE: &str = "fake: build with --features fake";

/// 64-bit FNV-1a of `parts`, each ended by a 0 byte: a seed that is the same
/// in every build and run (std's hasher may change between Rust versions).
pub fn seed_of(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.bytes().chain([0]) {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// A seed for a run without option `fake_seed`: the clock.
pub fn fresh_seed() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |d| d.as_nanos() as u64)
}

/// The seed option `fake_seed` gives (`None` when it's empty).
pub fn option_seed(fake_seed: &str) -> Option<u64> {
    (!fake_seed.is_empty()).then(|| seed_of(&[fake_seed]))
}

/// A check of `kind` and `locale` before a job runs.
pub fn check(kind: &str, locale: &str) -> Result<(), String> {
    if !cfg!(feature = "fake") {
        return Err(NO_FEATURE.into());
    }
    if !KINDS.contains(&kind) {
        return Err(format!("fake: no kind {kind:?}; one of {}", KINDS.join(" ")));
    }
    if !LOCALES.contains(&locale) {
        return Err(format!("fake: no locale {locale:?}; one of {}", LOCALES.join(" ")));
    }
    Ok(())
}

#[cfg(feature = "fake")]
mod generate {
    use fake::Fake;
    use fake::faker::{address, company, internet, job, lorem, name, phone_number};
    use fake::locales::*;
    use fake::rand::rngs::ChaCha8Rng;
    use fake::rand::{RngExt, SeedableRng};
    use polars::prelude::*;

    pub type Rng = ChaCha8Rng;

    pub fn rng(seed: u64) -> Rng {
        ChaCha8Rng::seed_from_u64(seed)
    }

    /// One text value of a locale `kind` in locale `l`.
    macro_rules! text_in {
        ($kind:expr, $l:expr, $rng:expr) => {{
            let (l, rng) = ($l, $rng);
            Some(match $kind {
                "name" => name::raw::Name(l).fake_with_rng(rng),
                "first_name" => name::raw::FirstName(l).fake_with_rng(rng),
                "last_name" => name::raw::LastName(l).fake_with_rng(rng),
                "email" => internet::raw::SafeEmail(l).fake_with_rng(rng),
                "phone" => phone_number::raw::PhoneNumber(l).fake_with_rng(rng),
                "address" => {
                    let n: String = address::raw::BuildingNumber(l).fake_with_rng(rng);
                    let s: String = address::raw::StreetName(l).fake_with_rng(rng);
                    format!("{n} {s}")
                }
                "city" => address::raw::CityName(l).fake_with_rng(rng),
                "country" => address::raw::CountryName(l).fake_with_rng(rng),
                "company" => company::raw::CompanyName(l).fake_with_rng(rng),
                "job" => job::raw::Title(l).fake_with_rng(rng),
                "word" => lorem::raw::Word(l).fake_with_rng(rng),
                "sentence" => lorem::raw::Sentence(l, 4..10).fake_with_rng(rng),
                "ipv4" => internet::raw::IPv4(l).fake_with_rng(rng),
                _ => return None,
            })
        }};
    }

    /// One value of `kind`: text, or a date, int or float for those kinds.
    pub fn value(kind: &str, locale: &str, rng: &mut Rng) -> Option<AnyValue<'static>> {
        Some(match kind {
            "uuid" => {
                let b: u128 = rng.random();
                // version 4, variant 1
                let b = (b & !(0xf << 76) | (0x4 << 76)) & !(0x3 << 62) | (0x2 << 62);
                let h = format!("{b:032x}");
                let u =
                    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]);
                AnyValue::StringOwned(u.into())
            }
            // 1970-01-01 to 2029-12-31
            "date" => AnyValue::Date(rng.random_range(0..21_915)),
            "int" => AnyValue::Int64(rng.random_range(0..10_000)),
            "float" => {
                AnyValue::Float64((rng.random_range(0.0..10_000.0f64) * 100.0).round() / 100.0)
            }
            _ => AnyValue::StringOwned(text(kind, locale, rng)?.into()),
        })
    }

    fn text(kind: &str, locale: &str, rng: &mut Rng) -> Option<String> {
        match locale {
            "en" => text_in!(kind, EN, rng),
            "fr_fr" => text_in!(kind, FR_FR, rng),
            "de_de" => text_in!(kind, DE_DE, rng),
            "it_it" => text_in!(kind, IT_IT, rng),
            "nl_nl" => text_in!(kind, NL_NL, rng),
            "pt_br" => text_in!(kind, PT_BR, rng),
            "pt_pt" => text_in!(kind, PT_PT, rng),
            "ja_jp" => text_in!(kind, JA_JP, rng),
            "zh_cn" => text_in!(kind, ZH_CN, rng),
            "zh_tw" => text_in!(kind, ZH_TW, rng),
            "ar_sa" => text_in!(kind, AR_SA, rng),
            "tr_tr" => text_in!(kind, TR_TR, rng),
            "fa_ir" => text_in!(kind, FA_IR, rng),
            "cy_gb" => text_in!(kind, CY_GB, rng),
            _ => None,
        }
    }
}

/// `n` values of `kind` from `seed`: the same seed gives the same column.
/// Text kinds give a text column; `date`, `int` and `float` typed ones.
pub fn column(name: &str, kind: &str, n: usize, seed: u64, locale: &str) -> Result<Column, String> {
    check(kind, locale)?;
    #[cfg(feature = "fake")]
    {
        let mut rng = generate::rng(seed);
        let vals: Vec<AnyValue> = (0..n)
            .map(|_| generate::value(kind, locale, &mut rng).ok_or(NO_FEATURE))
            .collect::<Result<_, _>>()?;
        let s = Series::from_any_values(name.into(), &vals, true).map_err(|e| e.to_string())?;
        Ok(s.into_column())
    }
    #[cfg(not(feature = "fake"))]
    {
        let _ = (name, n, seed);
        Err(NO_FEATURE.into())
    }
}

/// `setcol-fake`, `:fake-mask`: a fake text for each of `values` (cells as
/// text, `None` for null). Equal values get equal fakes, different values
/// different ones; null and empty text stay as they are. With `seed`
/// (option `fake_seed`), a value's fake comes from the seed, the column name
/// and the value, so it repeats across runs and sheets. Only when two values
/// draw the same fake does the second one depend on the other values: it
/// draws again, and after [`DRAWS`] tries gets a `-2`, `-3`, … suffix.
pub fn mask(
    values: &[Option<String>],
    kind: &str,
    locale: &str,
    column: &str,
    seed: Option<u64>,
) -> Result<Vec<Option<String>>, String> {
    check(kind, locale)?;
    #[cfg(feature = "fake")]
    {
        let mut shared = generate::rng(seed.unwrap_or_else(fresh_seed));
        let mut made: std::collections::HashMap<&str, String> = Default::default();
        let mut used: std::collections::HashSet<String> = Default::default();
        let salt = seed.map(|s| s.to_string());
        let mut out = Vec::with_capacity(values.len());
        for v in values {
            let v = match v.as_deref() {
                None => {
                    out.push(None);
                    continue;
                }
                Some("") => {
                    out.push(Some(String::new()));
                    continue;
                }
                Some(v) => v,
            };
            if let Some(f) = made.get(v) {
                out.push(Some(f.clone()));
                continue;
            }
            let mut own = salt.as_ref().map(|salt| generate::rng(seed_of(&[salt, column, v])));
            let rng = own.as_mut().unwrap_or(&mut shared);
            let mut draw =
                || generate::value(kind, locale, rng).map(|f| crate::sheet::any_text(&f));
            let first = draw().ok_or(NO_FEATURE)?;
            let mut fake = first.clone();
            let mut tries = 1;
            while used.contains(&fake) && tries < DRAWS {
                fake = draw().ok_or(NO_FEATURE)?;
                tries += 1;
            }
            let mut k = 2;
            while used.contains(&fake) {
                fake = format!("{first}-{k}");
                k += 1;
            }
            used.insert(fake.clone());
            made.insert(v, fake.clone());
            out.push(Some(fake));
        }
        Ok(out)
    }
    #[cfg(not(feature = "fake"))]
    {
        let _ = (values, column, seed);
        Err(NO_FEATURE.into())
    }
}

#[cfg(all(test, feature = "fake"))]
mod tests {
    use super::*;

    #[test]
    fn one_seed_gives_the_same_column_twice() {
        for kind in KINDS {
            let a = column("x", kind, 20, 7, "en").unwrap();
            assert_eq!(a, column("x", kind, 20, 7, "en").unwrap(), "{kind}");
            assert_ne!(a, column("x", kind, 20, 8, "en").unwrap(), "{kind}");
        }
        assert_eq!(column("d", "date", 3, 1, "en").unwrap().dtype(), &DataType::Date);
        for l in LOCALES {
            assert_eq!(column("n", "name", 5, 1, l).unwrap().len(), 5, "{l}");
        }
        let u = column("u", "uuid", 1, 3, "en").unwrap();
        let u = u.str().unwrap().get(0).unwrap().to_string();
        assert_eq!((u.len(), &u[14..15]), (36, "4"), "{u}");
    }

    #[test]
    fn mask_keeps_equal_values_equal_and_null_null() {
        let vals =
            [Some("a".to_string()), None, Some("b".into()), Some("a".into()), Some("".into())];
        let out = mask(&vals, "name", "en", "c", Some(1)).unwrap();
        assert_eq!(out[0], out[3]);
        assert_ne!(out[0], out[2]);
        assert_eq!(out[1], None);
        assert_eq!(out[4].as_deref(), Some(""));
        // one-to-one, even when the kind has few values
        let many: Vec<Option<String>> = (0..500).map(|i| Some(i.to_string())).collect();
        let words = mask(&many, "word", "en", "c", Some(1)).unwrap();
        let distinct: std::collections::HashSet<_> = words.iter().collect();
        assert_eq!(distinct.len(), 500);
        // seeded: the same value gives the same fake in any order, any column set
        let again = mask(&vals[2..3], "name", "en", "c", Some(1)).unwrap();
        assert_eq!(again[0], out[2]);
        let other = mask(&vals[2..3], "name", "en", "d", Some(1)).unwrap();
        assert_ne!(other[0], out[2]);
        assert!(check("nope", "en").is_err() && check("name", "xx").is_err());
    }
}
