//! The balance sheet `rules-show` prints (slice 73 PR 2, D-095; layout: the slice's DESIGN.md §1):
//! every resource, building and ship of a set with its cost, build time, draw and role; each
//! production chain with its balanced building counts; and the homeworld's start, its net output
//! (the engine's own flow solver on the starting buildings) and how long that output takes to pay
//! for each kind. Values are the authoring units, exact: the number Tom typed, not the game's
//! rounded display. Plain text by default, GitHub-flavoured markdown with `markdown`.

use std::collections::BTreeMap;

use voidforge_core::forest::{self, Class, Converter, Extractor, Network};
use voidforge_core::quantity::MS_PER_HOUR;
use voidforge_core::rules::{DISTANCE_UNITS_PER_WORLD_UNIT, GRAMS_PER_TON};

use crate::catalog::{Catalog, Display, Id, Role};

// --- Numbers ---

/// `1234567` as `1,234,567`.
fn grouped(n: u128) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        let left = digits.len().saturating_sub(i);
        if i > 0 && left.is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `n / per` as an exact decimal, grouped, trailing zeros dropped: `62.5`, `1,200`. `per` is a
/// power of ten here, so the decimal is finite; anything else is cut at 6 places.
fn decimal(n: i64, per: i64) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let n = u128::from(n.unsigned_abs());
    let per = u128::from(per.unsigned_abs().max(1));
    let whole = n.checked_div(per).unwrap_or(0);
    let mut rest = n.checked_rem(per).unwrap_or(0);
    let mut frac = String::new();
    while rest != 0 && frac.len() < 6 {
        rest = rest.saturating_mul(10);
        let digit = rest.checked_div(per).unwrap_or(0);
        frac.push(char::from_digit(u32::try_from(digit).unwrap_or(0), 10).unwrap_or('0'));
        rest = rest.checked_rem(per).unwrap_or(0);
    }
    if frac.is_empty() {
        format!("{sign}{}", grouped(whole))
    } else {
        format!("{sign}{}.{frac}", grouped(whole))
    }
}

fn tons(g: i64) -> String {
    decimal(g, GRAMS_PER_TON)
}

fn mass(g: i64) -> String {
    format!("{} t", tons(g))
}

fn rate(g_per_h: i64) -> String {
    format!("{} t/h", tons(g_per_h))
}

fn speed(du_per_h: i64) -> String {
    format!("{} u/h", decimal(du_per_h, DISTANCE_UNITS_PER_WORLD_UNIT))
}

/// A duration as its units, largest first: `12 h`, `1 h 30 min`, `12 s`.
fn duration(ms: i64) -> String {
    let mut left = ms;
    let mut parts = Vec::new();
    for (name, size) in [("h", MS_PER_HOUR), ("min", 60_000), ("s", 1_000), ("ms", 1)] {
        let n = left.checked_div(size).unwrap_or(0);
        if n > 0 {
            parts.push(format!("{} {name}", grouped(u128::from(n.unsigned_abs()))));
            left = left.checked_rem(size).unwrap_or(0);
        }
    }
    if parts.is_empty() {
        "0 s".into()
    } else {
        parts.join(" ")
    }
}

/// What a cost of `g` grams over `build_ms` draws each hour (D-022): the engine's own rate, which
/// validation already refused unless it is exact and fits.
fn draw_g_per_h(g: i64, build_ms: i64) -> i64 {
    voidforge_core::rules::build_rate_g_per_h(g, build_ms).unwrap_or(0)
}

/// A converter's output per hour from its intake; validation refused one beyond 64 bits.
fn output_g_per_h(intake: i64, a: i64, b: i64) -> i64 {
    crate::catalog::converter_output_g_per_h(intake, a, b).unwrap_or(0)
}

// --- Order and names ---

/// Entries in §10.1's order: `order` ascending, ties by id, those without one last.
fn ordered<T>(entries: &BTreeMap<Id, T>, display: impl Fn(&T) -> &Display) -> Vec<(&Id, &T)> {
    let mut v: Vec<_> = entries.iter().collect();
    v.sort_by_key(|(_, t)| {
        let order = display(t).order;
        (order.is_none(), order)
    });
    v
}

struct Names<'a>(&'a Catalog);

impl Names<'_> {
    /// A resource's short name: `ingots`.
    fn short(&self, r: &Id) -> String {
        self.0.resources.get(r).map_or_else(
            || r.as_str().to_owned(),
            |r| {
                r.display
                    .short
                    .clone()
                    .unwrap_or_else(|| r.display.name.clone())
            },
        )
    }

    fn building(&self, b: &Id) -> String {
        self.0
            .buildings
            .get(b)
            .map_or_else(|| b.as_str().to_owned(), |b| b.display.name.clone())
    }

    /// `1 Drill`, `2 Foundries`; a kind with no plural reads `Refinery × 2`, never `2 Refinery`
    /// (its plural defaults to its name, and the sheet is a document: dev-design on #107).
    fn building_count(&self, b: &Id, n: u32) -> String {
        match self.0.buildings.get(b) {
            Some(k) if n != 1 => match &k.display.plural {
                Some(plural) => format!("{n} {plural}"),
                None => format!("{} × {n}", k.display.name),
            },
            _ => format!("{n} {}", self.building(b)),
        }
    }

    /// Resources in §10.1's order, so a cell lists them as every other cell does.
    fn in_order<'c>(&self, cost: &'c BTreeMap<Id, i64>) -> Vec<(&'c Id, i64)> {
        let rank: BTreeMap<&Id, usize> = ordered(&self.0.resources, |r| &r.display)
            .into_iter()
            .enumerate()
            .map(|(i, (id, _))| (id, i))
            .collect();
        let mut v: Vec<_> = cost.iter().map(|(r, g)| (r, *g)).collect();
        v.sort_by_key(|(r, _)| rank.get(r).copied().unwrap_or(usize::MAX));
        v
    }

    /// `900 t ingots + 100 t steel`.
    fn cost(&self, cost: &BTreeMap<Id, i64>) -> String {
        let parts: Vec<String> = self
            .in_order(cost)
            .into_iter()
            .map(|(r, g)| format!("{} {}", mass(g), self.short(r)))
            .collect();
        if parts.is_empty() {
            "-".into()
        } else {
            parts.join(" + ")
        }
    }

    /// `112.5 + 12.5 t/h`, in the cost's order.
    fn draw(&self, cost: &BTreeMap<Id, i64>, build_ms: i64) -> String {
        let parts: Vec<String> = self
            .in_order(cost)
            .into_iter()
            .map(|(_, g)| tons(draw_g_per_h(g, build_ms)))
            .collect();
        if parts.is_empty() {
            "-".into()
        } else {
            format!("{} t/h", parts.join(" + "))
        }
    }

    /// §10.3's words without articles: `mines 10 t/h ore`.
    fn role(&self, role: &Role) -> String {
        match role {
            Role::Extractor {
                resource,
                rate_g_per_h,
            } => format!("mines {} {}", rate(*rate_g_per_h), self.short(resource)),
            Role::Converter {
                input,
                a,
                output,
                b,
                intake_g_per_h,
            } => format!(
                "turns {} {} into {} {}",
                rate(*intake_g_per_h),
                self.short(input),
                rate(output_g_per_h(*intake_g_per_h, *a, *b)),
                self.short(output)
            ),
            Role::Shipyard { parallel_builds } => {
                format!("builds {parallel_builds} ships at once")
            }
        }
    }
}

// --- Tables ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
}

struct Table {
    head: Vec<&'static str>,
    align: Vec<Align>,
    rows: Vec<Vec<String>>,
}

impl Table {
    fn new(columns: &[(&'static str, Align)]) -> Self {
        Self {
            head: columns.iter().map(|(h, _)| *h).collect(),
            align: columns.iter().map(|(_, a)| *a).collect(),
            rows: Vec::new(),
        }
    }

    fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
    }

    /// Two spaces between columns, numbers right, text left; the last column unpadded, so a long
    /// cell runs off the edge rather than breaking the table.
    fn text(&self, out: &mut String) {
        let width = |i: usize| {
            self.rows
                .iter()
                .map(|r| r.get(i).map_or(0, |c| c.chars().count()))
                .chain([self.head.get(i).map_or(0, |h| h.chars().count())])
                .max()
                .unwrap_or(0)
        };
        let widths: Vec<usize> = (0..self.head.len()).map(width).collect();
        let last = self.head.len().saturating_sub(1);
        let line = |cells: Vec<&str>, out: &mut String| {
            let mut s = String::new();
            for (i, cell) in cells.iter().enumerate() {
                let w = widths.get(i).copied().unwrap_or(0);
                if i > 0 {
                    s.push_str("  ");
                }
                let right = self.align.get(i) == Some(&Align::Right);
                if i == last && !right {
                    s.push_str(cell);
                } else if right {
                    s.push_str(&format!("{cell:>w$}"));
                } else {
                    s.push_str(&format!("{cell:<w$}"));
                }
            }
            out.push_str(s.trim_end());
            out.push('\n');
        };
        line(self.head.clone(), out);
        for r in &self.rows {
            line(r.iter().map(String::as_str).collect(), out);
        }
    }

    /// A GFM table; number columns right-aligned (`---:`).
    fn markdown(&self, out: &mut String) {
        let esc = |c: &str| c.replace('|', "\\|");
        out.push_str(&format!("| {} |\n", self.head.join(" | ")));
        let rule: Vec<&str> = self
            .align
            .iter()
            .map(|a| if *a == Align::Right { "---:" } else { "---" })
            .collect();
        out.push_str(&format!("| {} |\n", rule.join(" | ")));
        for r in &self.rows {
            let cells: Vec<String> = r.iter().map(|c| esc(c)).collect();
            out.push_str(&format!("| {} |\n", cells.join(" | ")));
        }
    }
}

// --- Chains ---

/// One production path: an extractor, then converters, ending at a resource no converter takes.
struct Chain<'a> {
    extractor: &'a Id,
    converters: Vec<&'a Id>,
}

fn chains(c: &Catalog) -> Vec<Chain<'_>> {
    let takes = |r: &Id| -> Vec<&Id> {
        ordered(&c.buildings, |b| &b.display)
            .into_iter()
            .filter(|(_, b)| matches!(&b.role, Role::Converter { input, .. } if input == r))
            .map(|(id, _)| id)
            .collect()
    };
    let mut out = Vec::new();
    for (id, b) in ordered(&c.buildings, |b| &b.display) {
        let Role::Extractor { resource, .. } = &b.role else {
            continue;
        };
        // Depth first; the converter graph is cycle-free (validation), so this ends.
        let mut stack: Vec<(&Id, Vec<&Id>)> = vec![(resource, Vec::new())];
        while let Some((r, path)) = stack.pop() {
            let next = takes(r);
            if next.is_empty() || path.len() > c.buildings.len() {
                out.push(Chain {
                    extractor: id,
                    converters: path,
                });
                continue;
            }
            for conv in next.into_iter().rev() {
                if let Some(Role::Converter { output, .. }) = c.buildings.get(conv).map(|b| &b.role)
                {
                    let mut p = path.clone();
                    p.push(conv);
                    stack.push((output, p));
                }
            }
        }
    }
    out
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 {
        a
    } else {
        gcd(b, a.checked_rem(b).unwrap_or(0))
    }
}

/// `a / b`, or 0 for a zero divisor.
fn div(a: u128, b: u128) -> u128 {
    a.checked_div(b).unwrap_or(0)
}

/// The balance line when the exact numbers can't be shown: true on every path that reaches it,
/// so it claims no reason (the lead on #107; 128-bit-scale counts are a known limit, D-095).
pub(crate) const TOO_LARGE: &str = "balanced: too large to show exactly";

/// A chain's balance (DESIGN §1.3), computed exactly: never clamped (R2 HIGH on #107).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Balance {
    /// The fewest whole buildings of each step that leave nothing over between steps.
    Counts(Vec<u128>),
    /// A count would pass 99: each step's ratio to the first, in hundredths, rounded to nearest.
    Ratios(Vec<u128>),
    /// The exact numbers don't fit 128 bits.
    TooLarge,
}

/// The balance of a chain whose steps are `(intake, output)` per building, the extractor's
/// intake being 0. Every product and quotient is checked; fractions are cross-reduced before
/// each multiplication, so only a truly huge exact answer is [`Balance::TooLarge`].
pub(crate) fn balanced(steps: &[(i64, i64)]) -> Balance {
    exact(steps).unwrap_or(Balance::TooLarge)
}

fn exact(steps: &[(i64, i64)]) -> Option<Balance> {
    // n_k / n_0 = Π out_j / in_(j+1), as num/den in lowest terms.
    let mut fracs: Vec<(u128, u128)> = vec![(1, 1)];
    for w in steps.windows(2) {
        let (Some(&(_, out)), Some(&(intake, _))) = (w.first(), w.get(1)) else {
            break;
        };
        let (n, d) = fracs.last().copied()?;
        let (mut out, mut intake) = (
            u128::from(out.unsigned_abs()),
            u128::from(intake.unsigned_abs()),
        );
        if out == 0 || intake == 0 {
            return None;
        }
        // (n·out)/(d·intake): reduce the new pair, then each factor against the other side, so
        // the product is in lowest terms and overflows only when the reduced result does
        // (R2 on #107: equal rates must cancel, not multiply).
        let g0 = gcd(out, intake);
        out = out.checked_div(g0)?;
        intake = intake.checked_div(g0)?;
        let g1 = gcd(n, intake);
        let g2 = gcd(out, d);
        let (n, d) = (n.checked_div(g1)?, d.checked_div(g2)?);
        out = out.checked_div(g2)?;
        intake = intake.checked_div(g1)?;
        fracs.push((n.checked_mul(out)?, d.checked_mul(intake)?));
    }
    // The counts: each fraction times the denominators' lcm, then divided by their gcd.
    let mut lcm: u128 = 1;
    for (_, d) in &fracs {
        lcm = lcm.checked_div(gcd(lcm, *d))?.checked_mul(*d)?;
    }
    let mut counts = Vec::with_capacity(fracs.len());
    for (n, d) in &fracs {
        counts.push(n.checked_mul(lcm.checked_div(*d)?)?);
    }
    let g = counts.iter().fold(0, |g, n| gcd(g, *n));
    let counts: Vec<u128> = counts
        .iter()
        .map(|n| n.checked_div(g))
        .collect::<Option<_>>()?;
    if counts.iter().all(|n| *n <= 99) {
        return Some(Balance::Counts(counts));
    }
    // Hundredths of n/d, rounded to nearest: (200·n + d) / 2d.
    let mut ratios = Vec::with_capacity(fracs.len());
    for (n, d) in &fracs {
        ratios.push(
            n.checked_mul(200)?
                .checked_add(*d)?
                .checked_div(d.checked_mul(2)?)?,
        );
    }
    Some(Balance::Ratios(ratios))
}

/// Hundredths as a decimal, trailing zeros dropped: `98` is `0.98`, `100` is `1`.
fn hundredths(h: u128) -> String {
    let (whole, frac) = (div(h, 100), h.checked_rem(100).unwrap_or(0));
    if frac == 0 {
        grouped(whole)
    } else {
        format!(
            "{}.{}",
            grouped(whole),
            format!("{frac:02}").trim_end_matches('0')
        )
    }
}

// --- The homeworld ---

/// Net grams per hour of each resource at the start, from the engine's flow solver on the
/// homeworld's starting buildings and stocks. `None` if it can't solve them.
fn homeworld_net(c: &Catalog) -> Option<BTreeMap<Id, i64>> {
    let mut extractors = Vec::new();
    let mut converters = Vec::new();
    let mut next = 0_u64;
    for (kind, count) in &c.homeworld.buildings {
        for _ in 0..*count {
            next = next.saturating_add(1);
            match &c.buildings.get(kind)?.role {
                Role::Extractor {
                    resource,
                    rate_g_per_h,
                } => extractors.push(Extractor {
                    id: next,
                    resource,
                    rated_g_per_h: *rate_g_per_h,
                }),
                Role::Converter {
                    input,
                    a,
                    output,
                    b,
                    intake_g_per_h,
                } => converters.push(Converter {
                    id: next,
                    input,
                    a: *a,
                    output,
                    b: *b,
                    rated_intake_g_per_h: *intake_g_per_h,
                }),
                Role::Shipyard { .. } => {}
            }
        }
    }
    let stocks = c
        .resources
        .iter()
        .map(|(id, r)| {
            let held = c.homeworld.stocks.get(id).copied().unwrap_or(0);
            (id, Class::of(held, r.planet_cap_g))
        })
        .collect();
    let network = Network {
        stocks,
        extractors,
        converters,
        draws: Vec::new(),
    };
    let flows = forest::solve(&network).ok()?;
    Some(
        c.resources
            .keys()
            .map(|r| (r.clone(), flows.stocks.get(&r).map_or(0, |f| f.net)))
            .collect(),
    )
}

/// What the homeworld makes at all (before consumption), to tell "makes no" from "no net".
fn homeworld_makes(c: &Catalog) -> BTreeMap<&Id, bool> {
    let mut makes: BTreeMap<&Id, bool> = c.resources.keys().map(|r| (r, false)).collect();
    for kind in c.homeworld.buildings.keys() {
        match c.buildings.get(kind).map(|b| &b.role) {
            Some(Role::Extractor { resource, .. }) => {
                makes.insert(resource, true);
            }
            Some(Role::Converter { output, .. }) => {
                makes.insert(output, true);
            }
            _ => {}
        }
    }
    makes
}

/// How long the homeworld's net output takes to pay `cost`: the slowest resource decides. An hour
/// or more in tenths of an hour, rounded to nearest; under an hour in minutes and seconds, rounded
/// up to the second, so never `0` (dev-design on #107: v0-fast's times are seconds).
fn homeworld_hours(
    names: &Names<'_>,
    cost: &BTreeMap<Id, i64>,
    net: &BTreeMap<Id, i64>,
    makes: &BTreeMap<&Id, bool>,
) -> String {
    // The slowest resource as a fraction of an hour: g / n.
    let mut worst: Option<(u128, u128)> = None;
    for (r, g) in names.in_order(cost) {
        let n = net.get(r).copied().unwrap_or(0);
        if n <= 0 {
            let what = if makes.get(r).copied().unwrap_or(false) {
                "makes no net"
            } else {
                "makes no"
            };
            return format!("never: the homeworld {what} {}", names.short(r));
        }
        let (g, n) = (u128::from(g.unsigned_abs()), u128::from(n.unsigned_abs()));
        // g/n > wg/wn  ⇔  g·wn > wg·n
        if worst.is_none_or(|(wg, wn)| g.saturating_mul(wn) > wg.saturating_mul(n)) {
            worst = Some((g, n));
        }
    }
    let Some((g, n)) = worst else {
        return "-".into();
    };
    let ceil = |unit: u128| {
        div(
            g.saturating_mul(unit).saturating_add(n.saturating_sub(1)),
            n,
        )
    };
    if g >= n {
        let tenths = div(g.saturating_mul(20).saturating_add(n), n.saturating_mul(2));
        let (whole, tenth) = (div(tenths, 10), tenths.checked_rem(10).unwrap_or(0));
        if tenth == 0 {
            format!("{} h", grouped(whole))
        } else {
            format!("{}.{tenth} h", grouped(whole))
        }
    } else {
        // Whole seconds, rounded up, in the Build column's style: `1 min 15 s`.
        let secs = i64::try_from(ceil(3_600).max(1)).unwrap_or(i64::MAX);
        duration(secs.saturating_mul(1_000))
    }
}

// --- The sheet ---

/// An "and"-free list: `a, b, c`.
fn list(items: &[String]) -> String {
    items.join(", ")
}

/// The sheet of `c`, a set loaded from `dir` with rules hash `hash` (hex).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one section after another, in the layout's order"
)]
pub fn sheet(c: &Catalog, dir: &str, hash: &str, markdown: bool) -> String {
    let names = Names(c);
    let mut out = String::new();
    let section = |out: &mut String, title: &str| {
        if markdown {
            let mut t = title.to_lowercase();
            if let Some(f) = t.get_mut(0..1) {
                f.make_ascii_uppercase();
            }
            out.push_str(&format!("\n## {t}\n\n"));
        } else {
            out.push_str(&format!("\n{title}\n"));
        }
    };
    let table = |out: &mut String, t: &Table| {
        if markdown {
            t.markdown(out)
        } else {
            t.text(out)
        }
    };
    let short_hash: String = hash.chars().take(12).collect();
    let header = [
        format!(
            "Rules {} (version {}) · {dir} · hash {short_hash}",
            c.name, c.version
        ),
        format!(
            "{} slots per planet · {} points per planet held",
            c.slots,
            grouped(u128::from(c.planet_score.unsigned_abs()))
        ),
    ];
    if markdown {
        out.push_str(&format!("{}  \n{}\n", header[0], header[1]));
    } else {
        out.push_str(&format!("{}\n{}\n", header[0], header[1]));
    }

    // RESOURCES
    let costs: Vec<&BTreeMap<Id, i64>> = c
        .buildings
        .values()
        .map(|b| &b.cost)
        .chain(c.ships.values().map(|s| &s.cost))
        .collect();
    let mut t = Table::new(&[
        ("Resource", Align::Left),
        ("Id", Align::Left),
        ("Cap", Align::Right),
        ("Score", Align::Left),
        ("Made by", Align::Left),
        ("Used by", Align::Left),
    ]);
    for (id, r) in ordered(&c.resources, |r| &r.display) {
        let made: Vec<String> = ordered(&c.buildings, |b| &b.display)
            .into_iter()
            .filter(|(_, b)| match &b.role {
                Role::Extractor { resource, .. } => resource == id,
                Role::Converter { output, .. } => output == id,
                Role::Shipyard { .. } => false,
            })
            .map(|(_, b)| b.display.name.clone())
            .collect();
        let mut used: Vec<String> = ordered(&c.buildings, |b| &b.display)
            .into_iter()
            .filter(|(_, b)| matches!(&b.role, Role::Converter { input, .. } if input == id))
            .map(|(_, b)| b.display.name.clone())
            .collect();
        let users: Vec<String> = ordered(&c.buildings, |b| &b.display)
            .into_iter()
            .filter(|(_, b)| b.cost.contains_key(id))
            .map(|(_, b)| b.display.name.clone())
            .chain(
                ordered(&c.ships, |s| &s.display)
                    .into_iter()
                    .filter(|(_, s)| s.cost.contains_key(id))
                    .map(|(_, s)| s.display.name.clone()),
            )
            .collect();
        if !costs.is_empty() && users.len() == costs.len() {
            used.push("every cost".into());
        } else if users.len() > 4 {
            used.push(format!("cost of {} kinds", users.len()));
        } else if !users.is_empty() {
            used.push(format!("cost of {}", list(&users)));
        }
        t.row(vec![
            r.display.name.clone(),
            id.as_str().to_owned(),
            mass(r.planet_cap_g),
            format!(
                "{} per {}",
                grouped(u128::from(r.score.points.unsigned_abs())),
                mass(r.score.per_g)
            ),
            if made.is_empty() {
                "nothing".into()
            } else {
                list(&made)
            },
            if used.is_empty() {
                "nothing".into()
            } else {
                used.join("; ")
            },
        ]);
    }
    section(&mut out, "RESOURCES");
    table(&mut out, &t);

    // BUILDINGS
    let mut t = Table::new(&[
        ("Building", Align::Left),
        ("Id", Align::Left),
        ("Cost", Align::Left),
        ("Build", Align::Right),
        ("Draw", Align::Right),
        ("Demolish", Align::Right),
        ("Score", Align::Right),
        ("Role", Align::Left),
    ]);
    for (id, b) in ordered(&c.buildings, |b| &b.display) {
        t.row(vec![
            b.display.name.clone(),
            id.as_str().to_owned(),
            names.cost(&b.cost),
            duration(b.build_time_ms),
            names.draw(&b.cost, b.build_time_ms),
            duration(b.demolition_time_ms),
            grouped(u128::from(b.score.unsigned_abs())),
            names.role(&b.role),
        ]);
    }
    section(&mut out, "BUILDINGS");
    table(&mut out, &t);

    // SHIPS
    let mut t = Table::new(&[
        ("Ship", Align::Left),
        ("Id", Align::Left),
        ("Cost", Align::Left),
        ("Build", Align::Right),
        ("Draw", Align::Right),
        ("Speed", Align::Right),
        ("Hold", Align::Right),
        ("Score", Align::Right),
        ("Colonizes", Align::Left),
    ]);
    for (id, s) in ordered(&c.ships, |s| &s.display) {
        t.row(vec![
            s.display.name.clone(),
            id.as_str().to_owned(),
            names.cost(&s.cost),
            duration(s.build_time_ms),
            names.draw(&s.cost, s.build_time_ms),
            speed(s.speed_du_per_h),
            if s.cargo_capacity_g == 0 {
                "-".into()
            } else {
                mass(s.cargo_capacity_g)
            },
            grouped(u128::from(s.score.unsigned_abs())),
            if s.colonizes {
                "yes".into()
            } else {
                "-".into()
            },
        ]);
    }
    section(&mut out, "SHIPS");
    table(&mut out, &t);

    // CHAINS
    let all = chains(c);
    let title =
        "CHAINS (one building each; balanced = the fewest whole buildings that leave nothing over)";
    if markdown {
        out.push_str("\n## Chains\n\nOne building each; balanced = the fewest whole buildings that leave nothing over.\n\n");
    } else {
        out.push_str(&format!("\n{title}\n"));
    }
    if all.is_empty() {
        out.push_str("No chains: nothing mines a resource.\n");
    }
    for chain in &all {
        let Some(Role::Extractor {
            resource,
            rate_g_per_h,
        }) = c.buildings.get(chain.extractor).map(|b| &b.role)
        else {
            continue;
        };
        let mut resources = vec![names.short(resource)];
        let mut steps = vec![format!(
            "{} {} {}",
            names.building(chain.extractor),
            rate(*rate_g_per_h),
            names.short(resource)
        )];
        let mut flows: Vec<(i64, i64)> = vec![(0, *rate_g_per_h)];
        let mut kinds = vec![chain.extractor];
        for conv in &chain.converters {
            if let Some(b) = c.buildings.get(*conv)
                && let Role::Converter {
                    output,
                    a,
                    b: per,
                    intake_g_per_h,
                    ..
                } = &b.role
            {
                resources.push(names.short(output));
                steps.push(format!(
                    "{} {}",
                    b.display.name,
                    names.role(&b.role).trim_start_matches("turns ")
                ));
                flows.push((*intake_g_per_h, output_g_per_h(*intake_g_per_h, *a, *per)));
                kinds.push(conv);
            }
        }
        let balance = match balanced(&flows) {
            Balance::Counts(counts) => {
                let parts: Vec<String> = kinds
                    .iter()
                    .zip(&counts)
                    .map(|(k, n)| format!("{} {n}", names.building(k)))
                    .collect();
                format!("balanced: {}", parts.join(" : "))
            }
            Balance::Ratios(ratios) => {
                let parts: Vec<String> = ratios.iter().map(|r| hundredths(*r)).collect();
                format!("balanced (ratios to the first step): {}", parts.join(" : "))
            }
            Balance::TooLarge => TOO_LARGE.to_owned(),
        };
        if markdown {
            out.push_str(&format!(
                "- {}: {}\n  - {balance}\n",
                resources.join(" → "),
                steps.join(" → ")
            ));
        } else {
            out.push_str(&format!(
                "{}\n  {}\n  {balance}\n",
                resources.join(" → "),
                steps.join(" → ")
            ));
        }
    }

    // HOMEWORLD
    section(&mut out, "HOMEWORLD");
    let hw = &c.homeworld;
    let built: Vec<String> = ordered(&c.buildings, |b| &b.display)
        .into_iter()
        .filter_map(|(id, _)| hw.buildings.get(id).map(|n| names.building_count(id, *n)))
        .collect();
    let stocked: Vec<String> = ordered(&c.resources, |r| &r.display)
        .into_iter()
        .filter_map(|(id, _)| {
            hw.stocks
                .get(id)
                .map(|g| format!("{} {}", mass(*g), names.short(id)))
        })
        .collect();
    let used: u32 = hw.buildings.values().copied().fold(0, u32::saturating_add);
    let mut start = vec![];
    start.push(if built.is_empty() {
        "Starts with no buildings".to_owned()
    } else {
        format!("Starts with {}", list(&built))
    });
    if !stocked.is_empty() {
        start.push(list(&stocked));
    }
    start.push(format!("{used} of {} slots used", c.slots));
    let solved = homeworld_net(c);
    let (net, net_label) = match &solved {
        Some(n) => (n.clone(), "Net per hour"),
        None => (
            per_building_net(c),
            "Net per hour (per-building rates, not the solver's)",
        ),
    };
    let nets: Vec<String> = ordered(&c.resources, |r| &r.display)
        .into_iter()
        .map(|(id, _)| {
            let g = net.get(id).copied().unwrap_or(0);
            let sign = if g > 0 { "+" } else { "" };
            format!("{} {sign}{}", names.short(id), rate(g))
        })
        .collect();
    let br = if markdown { "  \n" } else { "\n" };
    out.push_str(&format!(
        "{}{br}{net_label}: {}\n",
        start.join(" · "),
        list(&nets)
    ));
    out.push('\n');
    let makes = homeworld_makes(c);
    let mut t = Table::new(&[
        ("Kind", Align::Left),
        ("Cost", Align::Left),
        ("Homeworld time", Align::Left),
    ]);
    for (_, b) in ordered(&c.buildings, |b| &b.display) {
        t.row(vec![
            b.display.name.clone(),
            names.cost(&b.cost),
            homeworld_hours(&names, &b.cost, &net, &makes),
        ]);
    }
    for (_, s) in ordered(&c.ships, |s| &s.display) {
        t.row(vec![
            s.display.name.clone(),
            names.cost(&s.cost),
            homeworld_hours(&names, &s.cost, &net, &makes),
        ]);
    }
    table(&mut out, &t);
    let note = "Homeworld time: the cost ÷ the homeworld's net output of it, at the start; the slowest resource decides.";
    if markdown {
        out.push_str(&format!("\n{note}\n"));
    } else {
        out.push_str(&format!("{note}\n"));
    }
    out
}

/// The fallback net: each starting building at its rated rate, as if every input were there.
fn per_building_net(c: &Catalog) -> BTreeMap<Id, i64> {
    let mut net: BTreeMap<Id, i64> = c.resources.keys().map(|r| (r.clone(), 0)).collect();
    for (kind, count) in &c.homeworld.buildings {
        let n = i64::from(*count);
        match c.buildings.get(kind).map(|b| &b.role) {
            Some(Role::Extractor {
                resource,
                rate_g_per_h,
            }) => {
                let e = net.entry(resource.clone()).or_default();
                *e = e.saturating_add(rate_g_per_h.saturating_mul(n));
            }
            Some(Role::Converter {
                input,
                a,
                output,
                b,
                intake_g_per_h,
            }) => {
                let i = net.entry(input.clone()).or_default();
                *i = i.saturating_sub(intake_g_per_h.saturating_mul(n));
                let o = net.entry(output.clone()).or_default();
                *o = o.saturating_add(output_g_per_h(*intake_g_per_h, *a, *b).saturating_mul(n));
            }
            _ => {}
        }
    }
    net
}
