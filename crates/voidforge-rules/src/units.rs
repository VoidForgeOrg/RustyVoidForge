//! Unit strings: `"150 t"`, `"3 h"`, `"10 t/h"`, `"150 u"`, `"10 u/h"` (slice 72, D-088).
//!
//! Each converts exactly to the engine's integer units (grams, milliseconds, grams per hour,
//! distance units, distance units per hour) or is refused. The number is decimal, with optional
//! `,` or `_` thousands separators; no float is ever formed: the digits become an integer
//! mantissa and a decimal scale, and the conversion is checked integer arithmetic.

use voidforge_core::quantity::MS_PER_HOUR;
use voidforge_core::rules::{DISTANCE_UNITS_PER_WORLD_UNIT, GRAMS_PER_TON};

/// Grams per unit name.
const MASS: [(&str, i128); 3] = [("g", 1), ("kg", 1_000), ("t", GRAMS_PER_TON as i128)];

/// Milliseconds per unit name.
const DURATION: [(&str, i128); 5] = [
    ("ms", 1),
    ("s", 1_000),
    ("min", 60_000),
    ("h", MS_PER_HOUR as i128),
    ("d", 86_400_000),
];

/// A decimal number as written: `mantissa / 10^scale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Decimal {
    mantissa: i128,
    scale: u32,
}

/// Parses `"1,200.5"` into a non-negative [`Decimal`].
fn decimal(text: &str) -> Result<Decimal, String> {
    let bad = || format!("`{text}` is not a number (write digits, such as 1,200 or 1.5)");
    let (whole, fraction) = match text.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (text, None),
    };
    // Grouping: after a first group of 1 to 3 digits, each separator is followed by exactly three
    // digits, with one separator kind per number. So "2,5 t" (a decimal comma) is refused, not
    // read as 25 t.
    let separators: Vec<char> = whole.chars().filter(|c| *c == ',' || *c == '_').collect();
    if let Some(&kind) = separators.first() {
        let groups: Vec<&str> = whole.split(kind).collect();
        let grouped = separators.iter().all(|c| *c == kind)
            && (1..=3).contains(&groups[0].len())
            && groups[1..].iter().all(|g| g.len() == 3);
        if !grouped {
            return Err(format!(
                "`{text}` is not a number: `{kind}` separates groups of three digits (1{kind}200, 1{kind}000{kind}000); write a fraction with a point, such as 2.5"
            ));
        }
    }
    if whole.is_empty() {
        return Err(bad());
    }
    let mut mantissa: i128 = 0;
    for c in whole.chars().filter(|c| *c != ',' && *c != '_') {
        let digit = c.to_digit(10).ok_or_else(bad)?;
        mantissa = mantissa
            .checked_mul(10)
            .and_then(|m| m.checked_add(i128::from(digit)))
            .ok_or_else(|| format!("`{text}` is too large"))?;
    }
    let mut scale: u32 = 0;
    if let Some(fraction) = fraction {
        if fraction.is_empty() {
            return Err(bad());
        }
        for c in fraction.chars() {
            let digit = c.to_digit(10).ok_or_else(bad)?;
            mantissa = mantissa
                .checked_mul(10)
                .and_then(|m| m.checked_add(i128::from(digit)))
                .ok_or_else(|| format!("`{text}` is too large"))?;
            scale = scale.checked_add(1).ok_or_else(bad)?;
            if scale > 18 {
                return Err(format!("`{text}` has too many decimals"));
            }
        }
    }
    Ok(Decimal { mantissa, scale })
}

/// `value * num / (10^scale * den)`, exactly, within i64.
fn exact(value: Decimal, num: i128, den: i128, whole: &str, original: &str) -> Result<i64, String> {
    let ten = 10_i128
        .checked_pow(value.scale)
        .ok_or_else(|| format!("`{original}` has too many decimals"))?;
    let top = value
        .mantissa
        .checked_mul(num)
        .ok_or_else(|| format!("`{original}` is too large"))?;
    let bottom = ten
        .checked_mul(den)
        .ok_or_else(|| format!("`{original}` is too large"))?;
    // bottom is positive: 10^scale and den are both at least 1.
    if top.checked_rem(bottom) != Some(0) {
        return Err(format!("`{original}` is not a whole number of {whole}"));
    }
    let result = top
        .checked_div(bottom)
        .ok_or_else(|| format!("`{original}` is too large"))?;
    i64::try_from(result).map_err(|_| format!("`{original}` is too large"))
}

/// Splits `"150 t"` into the number and the unit.
fn number_and_unit(text: &str) -> Result<(Decimal, &str), String> {
    let mut parts = text.split_whitespace();
    let (Some(number), Some(unit), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!(
            "`{text}` is not a quantity: write a number, a space and a unit, such as \"150 t\""
        ));
    };
    Ok((decimal(number)?, unit))
}

fn lookup(table: &[(&str, i128)], unit: &str) -> Option<i128> {
    table
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|(_, f)| *f)
}

/// A mass, in grams: `g`, `kg` or `t`.
pub fn mass(text: &str) -> Result<i64, String> {
    let (value, unit) = number_and_unit(text)?;
    let factor =
        lookup(&MASS, unit).ok_or_else(|| format!("`{text}` is not a mass: use g, kg or t"))?;
    exact(value, factor, 1, "grams", text)
}

/// A duration, in milliseconds: `ms`, `s`, `min`, `h` or `d`.
pub fn duration(text: &str) -> Result<i64, String> {
    let (value, unit) = number_and_unit(text)?;
    let factor = lookup(&DURATION, unit)
        .ok_or_else(|| format!("`{text}` is not a duration: use ms, s, min, h or d"))?;
    exact(value, factor, 1, "milliseconds", text)
}

/// A mass rate, in grams per hour: a mass unit, `/`, a duration unit (`"10 t/h"`).
pub fn mass_rate(text: &str) -> Result<i64, String> {
    let (value, unit) = number_and_unit(text)?;
    let not = || format!("`{text}` is not a mass rate: write it as \"10 t/h\"");
    let (m, d) = unit.split_once('/').ok_or_else(not)?;
    let grams = lookup(&MASS, m).ok_or_else(not)?;
    let ms = lookup(&DURATION, d).ok_or_else(not)?;
    // grams per (ms milliseconds) = grams * MS_PER_HOUR / ms grams per hour.
    let num = grams.checked_mul(i128::from(MS_PER_HOUR)).ok_or_else(not)?;
    exact(value, num, ms, "grams per hour", text)
}

/// A distance, in distance units: `u` (one world unit is 1,000 distance units).
pub fn distance(text: &str) -> Result<i64, String> {
    let (value, unit) = number_and_unit(text)?;
    if unit != "u" {
        return Err(format!("`{text}` is not a distance: use u (world units)"));
    }
    exact(
        value,
        i128::from(DISTANCE_UNITS_PER_WORLD_UNIT),
        1,
        "distance units (thousandths of a world unit)",
        text,
    )
}

/// A speed, in distance units per hour: `u/h`.
pub fn speed(text: &str) -> Result<i64, String> {
    let (value, unit) = number_and_unit(text)?;
    if unit != "u/h" {
        return Err(format!("`{text}` is not a speed: use u/h"));
    }
    exact(
        value,
        i128::from(DISTANCE_UNITS_PER_WORLD_UNIT),
        1,
        "distance units per hour",
        text,
    )
}

/// `"10 t/h of iron_ore"`: a mass rate and the resource it is measured on.
pub fn rate_of(text: &str) -> Result<(i64, &str), String> {
    let (rate, resource) = text.split_once(" of ").ok_or_else(|| {
        format!("`{text}` must name its resource, such as \"10 t/h of iron_ore\"")
    })?;
    Ok((mass_rate(rate.trim())?, resource.trim()))
}

/// A parsed recipe: `a` grams of `input` become `b` grams of `output`, in lowest terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe<'a> {
    pub a: i64,
    pub input: &'a str,
    pub b: i64,
    pub output: &'a str,
}

/// `"3 scrap -> 2 iron_ingot"`. Several inputs (`"3 a + 1 b -> 2 c"`) are refused.
pub fn recipe<'a>(text: &'a str) -> Result<Recipe<'a>, String> {
    let (left, right) = text.split_once("->").ok_or_else(|| {
        format!("`{text}` is not a recipe: write it as \"1 iron_ore -> 2 iron_ingot\"")
    })?;
    if left.contains('+') || right.contains('+') {
        return Err(format!(
            "`{text}`: multi-input recipes are not supported (slice 72, RULING-8)"
        ));
    }
    let term = |side: &'a str| -> Result<(i64, &'a str), String> {
        let mut parts = side.split_whitespace();
        let (Some(n), Some(id), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!(
                "`{text}` is not a recipe: each side is a whole number and a resource id"
            ));
        };
        let n: i64 = n
            .parse()
            .ok()
            .filter(|n: &i64| *n > 0)
            .ok_or_else(|| format!("`{text}`: recipe amounts are positive whole numbers"))?;
        Ok((n, id))
    };
    let (a, input) = term(left)?;
    let (b, output) = term(right)?;
    let g = gcd(a, b);
    // g divides both and is at least 1.
    Ok(Recipe {
        a: a.checked_div(g).unwrap_or(a),
        input,
        b: b.checked_div(g).unwrap_or(b),
        output,
    })
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let r = a.checked_rem(b).unwrap_or(0);
        a = b;
        b = r;
    }
    a.max(1)
}
