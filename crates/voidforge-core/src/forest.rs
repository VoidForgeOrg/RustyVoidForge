//! The forest solver (slice 72 PR 2a, decision log D-090; PROPOSAL v4 §2.4, RULING-7 to
//! RULING-9): one planet's flows at an instant, for any catalog the narrowed model allows.
//!
//! **The model.** Each resource has one stock and one source: its extractors, or its converters,
//! which all take **one** input resource (alternative recipes share an input). The resources
//! therefore form a forest, each converted resource's parent being its input. Draws (builds) take
//! a resource at a rated rate; a build that costs several resources is one draw per resource.
//!
//! **The allocation** (§2.4, "in plain words"):
//! 1. An empty stock splits what it receives evenly among its claimants: each draw, and each
//!    product made from it (one claimant per product, however many buildings make it). A claimant
//!    takes no more than its claim; ties go to the lowest claimant (draws by id, then products by
//!    resource).
//! 2. A product's grant is split among the buildings making it evenly in input grams, up to each
//!    one's rated intake (`even_split`), and each makes `⌊x · b ÷ a⌋`.
//! 3. A full stock takes in only what it needs: its product's claim is the least input whose
//!    output covers the stock's consumption. Output above consumption is discarded:
//!    `max(0, O_r(I_r) − D_r)`, from the grant actually received (RULING-9).
//! 4. A product's buildings are never re-routed toward the better ratio (a named limit).
//!
//! Nothing here reads a World: the engine (PR 2b) builds a [`Network`] from a planet, and
//! `tests/forest_v0.rs` in testkit proves that on v0 this gives today's `flows_with`, field by
//! field. Every operation is checked: valid but extreme numbers give [`ForestError::Overflow`],
//! never a panic or a wrapped value.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

use crate::solver::even_split;

/// A stock's class at the instant solved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// At or below zero.
    Empty,
    /// Strictly between zero and its cap.
    Normal,
    /// At or above its cap.
    Full,
}

impl Class {
    /// The class of a stock holding `amount` grams under `cap`.
    #[must_use]
    pub fn of(amount: i64, cap: i64) -> Self {
        if amount <= 0 {
            Self::Empty
        } else if amount >= cap {
            Self::Full
        } else {
            Self::Normal
        }
    }
}

/// A building that extracts `resource` at a rated rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extractor<R> {
    /// The building's id: extractors of one resource share its output by id.
    pub id: u64,
    /// What it extracts.
    pub resource: R,
    /// Its rated rate, in grams per hour.
    pub rated_g_per_h: i64,
}

/// A building that turns `a` grams of `input` into `b` grams of `output`, taking in at most a
/// rated intake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Converter<R> {
    /// The building's id.
    pub id: u64,
    /// The resource it takes in.
    pub input: R,
    /// Input grams per batch: positive.
    pub a: i64,
    /// The resource it makes.
    pub output: R,
    /// Output grams per batch: positive.
    pub b: i64,
    /// Its rated intake, in grams of input per hour.
    pub rated_intake_g_per_h: i64,
}

/// A build (a construction or a ship build) drawing `resource` at a rated rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draw<R> {
    /// The build's id: draws on one stock tie-break by id.
    pub id: u64,
    /// The resource it draws.
    pub resource: R,
    /// Its rated rate, in grams per hour.
    pub rated_g_per_h: i64,
}

/// One planet at one instant: every stock's class, and every active building and build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network<R> {
    /// Every resource with a stock on the planet, and its class.
    pub stocks: BTreeMap<R, Class>,
    /// Operational extractors.
    pub extractors: Vec<Extractor<R>>,
    /// Operational converters.
    pub converters: Vec<Converter<R>>,
    /// Active draws.
    pub draws: Vec<Draw<R>>,
}

/// What one stock does at the instant solved, in grams per hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StockFlow {
    /// D: its consumption, its draws at rated plus its products' claims.
    pub demand: i64,
    /// For a converted resource: its claim at its input. 0 for an extracted one.
    pub claim: i64,
    /// For a converted resource: what its input granted it, I. 0 for an extracted one.
    pub granted: i64,
    /// What enters the stock: extraction, or `O(I)`.
    pub production: i64,
    /// What leaves it to its draws and products.
    pub outflow: i64,
    /// What a full stock discards: `max(0, O(I) − D)`; always 0 otherwise.
    pub discard: i64,
    /// production − discard − outflow.
    pub net: i64,
}

/// A converter's actual flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConverterFlow {
    /// Input taken in, x.
    pub intake: i64,
    /// Output made, `⌊x · b ÷ a⌋`.
    pub output: i64,
}

/// The flows of a [`Network`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flows<R> {
    /// Every stock's flows.
    pub stocks: BTreeMap<R, StockFlow>,
    /// Each extractor's actual rate, by id.
    pub extractors: BTreeMap<u64, i64>,
    /// Each converter's flows, by id.
    pub converters: BTreeMap<u64, ConverterFlow>,
    /// Each draw's delivered rate, by (id, resource).
    pub draws: BTreeMap<(u64, R), i64>,
}

/// Why a network can't be solved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ForestError {
    /// A building or build names a resource with no stock.
    #[error("no stock for {0}")]
    NoStock(String),
    /// The network breaks the narrowed model, which validation enforces (PROPOSAL §2.4).
    #[error("not a forest: {0}")]
    NotAForest(String),
    /// A batch size or a rate is out of range.
    #[error("invalid: {0}")]
    Invalid(String),
    /// A total left 64 bits.
    #[error("a rate total leaves 64 bits: {0}")]
    Overflow(&'static str),
}

fn sum(what: &'static str, items: impl IntoIterator<Item = i64>) -> Result<i64, ForestError> {
    items
        .into_iter()
        .try_fold(0i64, |s, x| s.checked_add(x))
        .ok_or(ForestError::Overflow(what))
}

/// A resource's source.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source<R> {
    /// Nothing produces it.
    None,
    /// Extracted: the extractors' indexes.
    Extracted(Vec<usize>),
    /// Converted from one input: the input and the converters' indexes.
    Converted(R, Vec<usize>),
}

/// The checked shape of a network: sources, children and a topological order.
struct Shape<R> {
    source: BTreeMap<R, Source<R>>,
    /// Each resource's products, in resource order.
    products: BTreeMap<R, Vec<R>>,
    /// Each resource's draws' indexes, by draw id.
    draws: BTreeMap<R, Vec<usize>>,
    /// Inputs before their products.
    order: Vec<R>,
}

fn shape<R: Ord + Copy + Debug>(n: &Network<R>) -> Result<Shape<R>, ForestError> {
    let known = |r: &R| {
        if n.stocks.contains_key(r) {
            Ok(())
        } else {
            Err(ForestError::NoStock(format!("{r:?}")))
        }
    };
    let mut source: BTreeMap<R, Source<R>> = n.stocks.keys().map(|r| (*r, Source::None)).collect();
    // Extractors and converters are buildings, so they share one id space; a draw is keyed by
    // its id and resource.
    let mut buildings = BTreeSet::new();
    for id in n
        .extractors
        .iter()
        .map(|e| e.id)
        .chain(n.converters.iter().map(|c| c.id))
    {
        if !buildings.insert(id) {
            return Err(ForestError::Invalid(format!("building {id} appears twice")));
        }
    }
    let mut draw_keys = BTreeSet::new();
    for d in &n.draws {
        if !draw_keys.insert((d.id, d.resource)) {
            return Err(ForestError::Invalid(format!(
                "draw {} of {:?} appears twice",
                d.id, d.resource
            )));
        }
    }
    for (i, e) in n.extractors.iter().enumerate() {
        known(&e.resource)?;
        if e.rated_g_per_h < 0 {
            return Err(ForestError::Invalid(format!("extractor {} rate", e.id)));
        }
        match source.get_mut(&e.resource) {
            Some(s @ Source::None) => *s = Source::Extracted(vec![i]),
            Some(Source::Extracted(v)) => v.push(i),
            _ => {
                return Err(ForestError::NotAForest(format!(
                    "{:?} is both extracted and converted",
                    e.resource
                )));
            }
        }
    }
    for (i, c) in n.converters.iter().enumerate() {
        known(&c.input)?;
        known(&c.output)?;
        if c.a <= 0 || c.b <= 0 || c.rated_intake_g_per_h < 0 {
            return Err(ForestError::Invalid(format!(
                "converter {} batch or rate",
                c.id
            )));
        }
        if c.input == c.output {
            return Err(ForestError::NotAForest(format!(
                "{:?} is made from itself",
                c.output
            )));
        }
        match source.get_mut(&c.output) {
            Some(s @ Source::None) => *s = Source::Converted(c.input, vec![i]),
            Some(Source::Converted(input, v)) if *input == c.input => v.push(i),
            Some(Source::Converted(input, _)) => {
                return Err(ForestError::NotAForest(format!(
                    "{:?} is made from both {input:?} and {:?}",
                    c.output, c.input
                )));
            }
            _ => {
                return Err(ForestError::NotAForest(format!(
                    "{:?} is both extracted and converted",
                    c.output
                )));
            }
        }
    }
    let mut draws: BTreeMap<R, Vec<usize>> = BTreeMap::new();
    for (i, d) in n.draws.iter().enumerate() {
        known(&d.resource)?;
        if d.rated_g_per_h < 0 {
            return Err(ForestError::Invalid(format!("draw {} rate", d.id)));
        }
        draws.entry(d.resource).or_default().push(i);
    }
    for v in draws.values_mut() {
        v.sort_by_key(|&i| n.draws[i].id);
    }
    // Sort sources' buildings by id, so the split is by id whatever the input order.
    for s in source.values_mut() {
        match s {
            Source::Extracted(v) => v.sort_by_key(|&i| n.extractors[i].id),
            Source::Converted(_, v) => v.sort_by_key(|&i| n.converters[i].id),
            Source::None => {}
        }
    }
    let mut products: BTreeMap<R, Vec<R>> = BTreeMap::new();
    for (r, s) in &source {
        if let Source::Converted(input, _) = s {
            products.entry(*input).or_default().push(*r);
        }
    }
    // Inputs before products; a cycle is refused (validation refuses it first).
    let mut order = Vec::with_capacity(source.len());
    let mut placed = BTreeSet::new();
    for r in source.keys() {
        let mut chain = Vec::new();
        let mut at = *r;
        while !placed.contains(&at) {
            if chain.contains(&at) {
                return Err(ForestError::NotAForest(format!("a cycle through {at:?}")));
            }
            chain.push(at);
            match &source[&at] {
                Source::Converted(input, _) => at = *input,
                _ => break,
            }
        }
        for x in chain.into_iter().rev() {
            if placed.insert(x) {
                order.push(x);
            }
        }
    }
    Ok(Shape {
        source,
        products,
        draws,
        order,
    })
}

/// `W_r(I)`: the split of input `granted` among a resource's converters, each converter's intake
/// and output, and the total output `O_r(I)`.
fn split<R>(
    n: &Network<R>,
    converters: &[usize],
    granted: i64,
) -> Result<(Vec<ConverterFlow>, i64), ForestError> {
    let rated: Vec<(u64, i64)> = converters
        .iter()
        .map(|&i| (n.converters[i].id, n.converters[i].rated_intake_g_per_h))
        .collect();
    let x = even_split(granted, &rated);
    let mut flows = Vec::with_capacity(x.len());
    for (&i, &xi) in converters.iter().zip(&x) {
        let c = &n.converters[i];
        // x ≤ rated intake and b fit i64, so the product fits i128; a is positive.
        let made = i128::from(xi)
            .checked_mul(i128::from(c.b))
            .and_then(|m| m.checked_div(i128::from(c.a)))
            .and_then(|m| i64::try_from(m).ok())
            .ok_or(ForestError::Overflow("converter output"))?;
        flows.push(ConverterFlow {
            intake: xi,
            output: made,
        });
    }
    let total = sum("product output", flows.iter().map(|f| f.output))?;
    Ok((flows, total))
}

/// The least input in `0..=rated` whose output reaches `demand`, or `rated` if none does. The
/// output is non-decreasing in the input, so a binary search finds it.
fn least_sufficient<R>(
    n: &Network<R>,
    converters: &[usize],
    rated: i64,
    demand: i64,
) -> Result<i64, ForestError> {
    if split(n, converters, rated)?.1 < demand {
        return Ok(rated);
    }
    let (mut lo, mut hi) = (0i64, rated);
    // Invariant: O(hi) ≥ demand; every I < lo has O(I) < demand.
    while lo < hi {
        // lo < hi, both in 0..=rated, so the midpoint is in range and below hi.
        let mid = lo.strict_add(hi.strict_sub(lo).strict_div(2));
        if split(n, converters, mid)?.1 >= demand {
            hi = mid;
        } else {
            lo = mid.strict_add(1);
        }
    }
    Ok(hi)
}

/// Solves a network: the claims bottom-up, then the grants and productions top-down.
///
/// # Errors
/// [`ForestError`]: a building names a resource with no stock, the network isn't a forest of the
/// narrowed model, a batch or rate is out of range, or a total leaves 64 bits.
pub fn solve<R: Ord + Copy + Debug>(n: &Network<R>) -> Result<Flows<R>, ForestError> {
    let s = shape(n)?;
    let mut stocks: BTreeMap<R, StockFlow> = BTreeMap::new();
    let empty = Vec::new();
    let draws_of = |r: &R| s.draws.get(r).unwrap_or(&empty);
    let products_of = |r: &R| s.products.get(r).map_or(&[][..], Vec::as_slice);

    // Bottom-up: D and the claims, products before their inputs.
    for r in s.order.iter().rev() {
        let draws = sum(
            "draw demand",
            draws_of(r).iter().map(|&i| n.draws[i].rated_g_per_h),
        )?;
        let products = sum(
            "product claims",
            products_of(r).iter().map(|p| stocks[p].claim),
        )?;
        let demand = draws
            .checked_add(products)
            .ok_or(ForestError::Overflow("demand"))?;
        let claim = match &s.source[r] {
            Source::Converted(_, cs) => {
                let rated = sum(
                    "rated intake",
                    cs.iter().map(|&i| n.converters[i].rated_intake_g_per_h),
                )?;
                if n.stocks[r] == Class::Full {
                    least_sufficient(n, cs, rated, demand)?
                } else {
                    rated
                }
            }
            _ => 0,
        };
        stocks.insert(
            *r,
            StockFlow {
                demand,
                claim,
                ..StockFlow::default()
            },
        );
    }

    // Top-down: production, then each claimant's grant.
    let mut extractors = BTreeMap::new();
    let mut converters = BTreeMap::new();
    let mut delivered = BTreeMap::new();
    for r in &s.order {
        let class = n.stocks[r];
        let StockFlow {
            demand, granted, ..
        } = stocks[r];
        let production = match &s.source[r] {
            Source::None => 0,
            Source::Extracted(es) => {
                let list: Vec<(u64, i64)> = es
                    .iter()
                    .map(|&i| (n.extractors[i].id, n.extractors[i].rated_g_per_h))
                    .collect();
                let rated = sum("extraction", list.iter().map(|e| e.1))?;
                let actual = if class == Class::Full {
                    rated.min(demand)
                } else {
                    rated
                };
                for (e, got) in list.iter().zip(even_split(actual, &list)) {
                    extractors.insert(e.0, got);
                }
                actual
            }
            Source::Converted(_, cs) => {
                let (flows, total) = split(n, cs, granted)?;
                for (&i, f) in cs.iter().zip(flows) {
                    converters.insert(n.converters[i].id, f);
                }
                total
            }
        };
        // The claimants, in tie order: draws by id, then products by resource. Ids for
        // even_split are positions, so that order is the order of ties.
        let mut claims: Vec<i64> = draws_of(r)
            .iter()
            .map(|&i| n.draws[i].rated_g_per_h)
            .collect();
        claims.extend(products_of(r).iter().map(|p| stocks[p].claim));
        let grants = if class == Class::Empty {
            let positioned: Vec<(u64, i64)> = claims
                .iter()
                .enumerate()
                .map(|(k, &c)| (k as u64, c))
                .collect();
            even_split(production, &positioned)
        } else {
            claims
        };
        let draw_count = draws_of(r).len();
        for (&i, &g) in draws_of(r).iter().zip(&grants) {
            delivered.insert((n.draws[i].id, *r), g);
        }
        for (p, &g) in products_of(r).iter().zip(&grants[draw_count..]) {
            if let Some(f) = stocks.get_mut(p) {
                f.granted = g;
            }
        }
        let outflow = sum("outflow", grants.iter().copied())?;
        // D ≤ i64::MAX and production ≥ 0, so the difference fits.
        let discard = if class == Class::Full {
            production.strict_sub(demand).max(0)
        } else {
            0
        };
        // production, discard and outflow are each in 0..=i64::MAX, and discard ≤ production.
        let net = production
            .strict_sub(discard)
            .checked_sub(outflow)
            .ok_or(ForestError::Overflow("net"))?;
        if let Some(f) = stocks.get_mut(r) {
            f.production = production;
            f.outflow = outflow;
            f.discard = discard;
            f.net = net;
        }
    }
    Ok(Flows {
        stocks,
        extractors,
        converters,
        draws: delivered,
    })
}

#[cfg(test)]
mod tests;
