//! The forest solver's cases (PROPOSAL v4 §2.7, RULING-9), its independent allocation oracle,
//! and the port of `sim/forest.py`: consistency at every solve and the influence-set bound on
//! crossings, over exact rational advances.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;

use super::*;

type R = &'static str;

/// A network builder: `stock(name, class)`, then the buildings.
#[derive(Default, Clone)]
struct B(Network<R>);

impl Default for Network<R> {
    fn default() -> Self {
        Self {
            stocks: BTreeMap::new(),
            extractors: vec![],
            converters: vec![],
            draws: vec![],
        }
    }
}

impl B {
    fn stock(mut self, r: R, c: Class) -> Self {
        self.0.stocks.insert(r, c);
        self
    }
    fn ext(mut self, id: u64, r: R, rate: i64) -> Self {
        self.0.extractors.push(Extractor {
            id,
            resource: r,
            rated_g_per_h: rate,
        });
        self
    }
    fn conv(mut self, id: u64, input: R, a: i64, output: R, b: i64, rated: i64) -> Self {
        self.0.converters.push(Converter {
            id,
            input,
            a,
            output,
            b,
            rated_intake_g_per_h: rated,
        });
        self
    }
    fn draw(mut self, id: u64, r: R, rate: i64) -> Self {
        self.0.draws.push(Draw {
            id,
            resource: r,
            rated_g_per_h: rate,
        });
        self
    }
    fn solve(&self) -> Flows<R> {
        solve(&self.0).unwrap()
    }
}

use Class::{Empty as E, Full as F, Normal as N};

/// Conservation at every stock: production = discard + outflow + net, the discard never
/// negative, and only a full stock discards.
fn conserves(n: &Network<R>, f: &Flows<R>) {
    for (r, s) in &f.stocks {
        assert_eq!(s.production, s.discard + s.outflow + s.net, "{r}");
        assert!(s.discard >= 0, "{r}");
        if n.stocks[r] != F {
            assert_eq!(s.discard, 0, "{r}");
        }
        if n.stocks[r] == E {
            assert!(s.net >= 0, "{r}: an empty stock never drains");
        }
        if n.stocks[r] == F {
            assert!(s.net <= 0, "{r}: a full stock never fills");
        }
    }
    // Input taken by converters equals the grants to their products.
    for (r, s) in &f.stocks {
        let intake: i64 = n
            .converters
            .iter()
            .filter(|c| c.output == *r)
            .map(|c| f.converters[&c.id].intake)
            .sum();
        assert_eq!(intake, s.granted, "{r}: intake is the grant");
        let made: i64 = n
            .converters
            .iter()
            .filter(|c| c.output == *r)
            .map(|c| f.converters[&c.id].output)
            .sum();
        if n.converters.iter().any(|c| c.output == *r) {
            assert_eq!(
                made, s.production,
                "{r}: production is the converters' output"
            );
        }
    }
}

/// The max-min split of `supply` among `claims`, ties to the lowest index, by sort and fill: the
/// highest level L with Σ min(c, L) ≤ supply, then one gram each to the lowest-index claimants
/// above L. Fast at any rate, and it shares no code with the solver (review-r1 R1-1 on 3ec2686).
fn fill_split(supply: i64, claims: &[i64]) -> Vec<i64> {
    let total: i128 = claims.iter().map(|&c| i128::from(c)).sum();
    if i128::from(supply) >= total {
        return claims.to_vec();
    }
    let supply = i128::from(supply.max(0));
    let mut sorted: Vec<i128> = claims.iter().map(|&c| i128::from(c)).collect();
    sorted.sort_unstable();
    // Fill level by level: below each sorted claim, every claimant still open takes the same.
    let (mut used, mut level, mut open) = (0i128, 0i128, sorted.len() as i128);
    for &c in &sorted {
        let step = (c - level) * open;
        if used + step > supply {
            break;
        }
        used += step;
        level = c;
        open -= 1;
    }
    if open > 0 {
        let rise = (supply - used) / open;
        level += rise;
        used += rise * open;
    }
    let mut left = supply - used;
    claims
        .iter()
        .map(|&c| {
            let c = i128::from(c);
            let mut got = c.min(level);
            if c > level && left > 0 {
                got += 1;
                left -= 1;
            }
            got as i64
        })
        .collect()
}

/// Checks a solve against the model's definitions, at any rate (review-r1 R1-1): every split is
/// the max-min split, every output is floor(x·b÷a) in i128, a full stock's claim is the least
/// sufficient input, and every grant, production and demand is as defined.
fn definitions_hold(n: &Network<R>, f: &Flows<R>) -> Result<(), TestCaseError> {
    let output = |cs: &[&Converter<R>], input: i64| -> i128 {
        let rated: Vec<i64> = cs.iter().map(|c| c.rated_intake_g_per_h).collect();
        fill_split(input, &rated)
            .iter()
            .zip(cs)
            .map(|(&x, c)| i128::from(x) * i128::from(c.b) / i128::from(c.a))
            .sum()
    };
    for (r, s) in &f.stocks {
        let class = n.stocks[r];
        let mut cs: Vec<&Converter<R>> = n.converters.iter().filter(|c| c.output == *r).collect();
        cs.sort_by_key(|c| c.id);
        let mut es: Vec<&Extractor<R>> = n.extractors.iter().filter(|e| e.resource == *r).collect();
        es.sort_by_key(|e| e.id);
        let mut ds: Vec<&Draw<R>> = n.draws.iter().filter(|d| d.resource == *r).collect();
        ds.sort_by_key(|d| d.id);
        let products: Vec<R> = {
            let mut p: Vec<R> = n
                .converters
                .iter()
                .filter(|c| c.input == *r)
                .map(|c| c.output)
                .collect();
            p.sort_unstable();
            p.dedup();
            p
        };
        // Demand: rated draws plus the products' claims.
        let demand: i128 = ds.iter().map(|d| i128::from(d.rated_g_per_h)).sum::<i128>()
            + products
                .iter()
                .map(|p| i128::from(f.stocks[p].claim))
                .sum::<i128>();
        prop_assert_eq!(i128::from(s.demand), demand, "{}: demand", r);
        if !cs.is_empty() {
            let rated: i64 = cs.iter().map(|c| c.rated_intake_g_per_h).sum();
            // The claim: rated unless full, and then the least sufficient input.
            if class == F {
                let c = s.claim;
                let enough = output(&cs, c) >= demand;
                let least = c == 0 || output(&cs, c - 1) < demand;
                prop_assert!(
                    (enough && least) || (c == rated && output(&cs, rated) < demand),
                    "{}: claim {} is not the least sufficient input for demand {}",
                    r,
                    c,
                    demand
                );
            } else {
                prop_assert_eq!(s.claim, rated, "{}: claim", r);
            }
            // The split of the grant and each output.
            let x = fill_split(
                s.granted,
                &cs.iter()
                    .map(|c| c.rated_intake_g_per_h)
                    .collect::<Vec<_>>(),
            );
            for (c, &xi) in cs.iter().zip(&x) {
                let flow = f.converters[&c.id];
                prop_assert_eq!(flow.intake, xi, "converter {}: intake", c.id);
                prop_assert_eq!(
                    i128::from(flow.output),
                    i128::from(xi) * i128::from(c.b) / i128::from(c.a),
                    "converter {}: output",
                    c.id
                );
            }
        }
        if !es.is_empty() {
            let rated: i64 = es.iter().map(|e| e.rated_g_per_h).sum();
            let actual = if class == F {
                i128::from(rated).min(demand) as i64
            } else {
                rated
            };
            prop_assert_eq!(s.production, actual, "{}: extraction", r);
            let got = fill_split(
                actual,
                &es.iter().map(|e| e.rated_g_per_h).collect::<Vec<_>>(),
            );
            for (e, &g) in es.iter().zip(&got) {
                prop_assert_eq!(f.extractors[&e.id], g, "extractor {}", e.id);
            }
        }
        // Grants: the claims, or at an empty stock their max-min split of production, ties to
        // draws by id, then products by resource.
        let mut claims: Vec<i64> = ds.iter().map(|d| d.rated_g_per_h).collect();
        claims.extend(products.iter().map(|p| f.stocks[p].claim));
        let grants = if class == E {
            fill_split(s.production, &claims)
        } else {
            claims
        };
        let mut got: Vec<i64> = ds.iter().map(|d| f.draws[&(d.id, *r)]).collect();
        got.extend(products.iter().map(|p| f.stocks[p].granted));
        prop_assert_eq!(got, grants, "{}: grants", r);
    }
    Ok(())
}

#[test]
fn fill_split_is_the_gram_by_gram_split() {
    for supply in 0..40 {
        for claims in [
            vec![],
            vec![5],
            vec![3, 3],
            vec![0, 7, 2],
            vec![4, 1, 9, 4],
            vec![10, 0, 10],
        ] {
            assert_eq!(
                fill_split(supply, &claims),
                naive_split(supply, &claims),
                "{supply} {claims:?}"
            );
        }
    }
}

// --- RULING-9: the discard on the written formula ---

#[test]
fn a_zero_grant_discards_nothing() {
    // Full Y, 1 X -> 2 Y rated 1 with D = 1, and X empty producing 0: net −1, discard 0.
    let b = B::default()
        .stock("x", E)
        .stock("y", F)
        .conv(1, "x", 1, "y", 2, 1)
        .draw(2, "y", 1);
    let f = b.solve();
    let y = f.stocks["y"];
    assert_eq!((y.claim, y.granted, y.production), (1, 0, 0));
    assert_eq!((y.discard, y.net), (0, -1));
    conserves(&b.0, &f);
}

#[test]
fn rated_production_below_demand_discards_nothing() {
    // Max output 1 with D = 3: net −2, discard 0.
    let b = B::default()
        .stock("x", N)
        .stock("y", F)
        .conv(1, "x", 1, "y", 1, 1)
        .draw(2, "y", 3);
    let f = b.solve();
    let y = f.stocks["y"];
    assert_eq!((y.claim, y.granted, y.production), (1, 1, 1));
    assert_eq!((y.discard, y.net), (0, -2));
    conserves(&b.0, &f);
}

#[test]
fn an_exact_grant_pins_the_stock() {
    let b = B::default()
        .stock("x", N)
        .stock("y", F)
        .conv(1, "x", 1, "y", 2, 5)
        .draw(2, "y", 4);
    let y = b.solve().stocks["y"];
    assert_eq!((y.claim, y.production, y.discard, y.net), (2, 4, 0, 0));
}

#[test]
fn an_overshooting_grant_discards_under_one_batch() {
    // RULING-3: k = 2 with demand 1: intake 1, output 2, 1 discarded, net 0.
    let b = B::default()
        .stock("x", N)
        .stock("y", F)
        .conv(1, "x", 1, "y", 2, 5)
        .draw(2, "y", 1);
    let f = b.solve();
    let y = f.stocks["y"];
    assert_eq!((y.claim, y.granted, y.production), (1, 1, 2));
    assert_eq!((y.discard, y.net), (1, 0));
    conserves(&b.0, &f);
    // D = 3: claim 2, output 4, 1 discarded.
    let y = b.clone().draw(3, "y", 2).solve().stocks["y"];
    assert_eq!((y.claim, y.production, y.discard, y.net), (2, 4, 1, 0));
}

#[test]
fn a_partial_grant_drains_without_discard() {
    // X empty producing 1; Y full wants 2 (D = 3 at 1 -> 2): granted 1, output 2, net −1.
    let b = B::default()
        .stock("x", E)
        .ext(1, "x", 1)
        .stock("y", F)
        .conv(2, "x", 1, "y", 2, 5)
        .draw(3, "y", 3);
    let f = b.solve();
    let y = f.stocks["y"];
    assert_eq!((y.claim, y.granted, y.production), (2, 1, 2));
    assert_eq!((y.discard, y.net), (0, -1));
    conserves(&b.0, &f);
}

#[test]
fn three_to_two_with_two_supplied_makes_one() {
    // 3 X -> 2 Y with X's supply at 2: output 1, and Y drains at 1 g/h (a partial batch).
    let b = B::default()
        .stock("x", E)
        .ext(1, "x", 2)
        .stock("y", N)
        .conv(2, "x", 3, "y", 2, 6)
        .draw(3, "y", 2);
    let f = b.solve();
    assert_eq!(
        f.converters[&2],
        ConverterFlow {
            intake: 2,
            output: 1
        }
    );
    assert_eq!(f.stocks["y"].net, -1);
    conserves(&b.0, &f);
}

#[test]
fn zero_grants_everywhere_are_still_conserved() {
    let b = B::default()
        .stock("x", E)
        .stock("y", E)
        .conv(1, "x", 2, "y", 3, 4)
        .draw(2, "y", 5)
        .draw(3, "x", 1);
    let f = b.solve();
    assert!(f.draws.values().all(|&g| g == 0));
    assert!(f.stocks.values().all(|s| s.net == 0 && s.production == 0));
    conserves(&b.0, &f);
}

// --- §2.4's cases ---

/// X extracted at 13. Y from X by A (1 -> 1, rated 10) and B (2 -> 1, rated 10), with a draw
/// of 6. Z from X by C (1 -> 1, rated 10). X is empty.
fn per_building_case(y: Class, mirrored: bool) -> B {
    let (ya, yb, z) = if mirrored { (30, 20, 10) } else { (10, 20, 30) };
    B::default()
        .stock("x", E)
        .ext(1, "x", 13)
        .stock("y", y)
        .conv(ya, "x", 1, "y", 1, 10)
        .conv(yb, "x", 2, "y", 1, 10)
        .draw(5, "y", 6)
        .stock("z", N)
        .conv(z, "x", 1, "z", 1, 10)
}

#[test]
fn the_per_building_counterexample_is_consistent_per_product() {
    for mirrored in [false, true] {
        let full = per_building_case(F, mirrored).solve();
        let below = per_building_case(N, mirrored).solve();
        // Y gets 7 of X's 13 in both states (Z 6; the odd gram to the lowest product, y), split
        // [4, 3]: 4 + 1 = 5, net −1 either way.
        assert_eq!(full.converters, below.converters, "mirrored {mirrored}");
        assert_eq!(full.draws, below.draws);
        assert_eq!(full.stocks["y"].granted, 7);
        assert_eq!(full.stocks["y"].net, -1);
        assert_eq!(below.stocks["y"].net, -1);
        conserves(&per_building_case(F, mirrored).0, &full);
    }
}

#[test]
fn different_ratios_sharing_an_input_at_a_full_stock() {
    // RULING-7's case: Y made from X at 1 -> 1 and 1 -> 2, Y full. Covering: X normal.
    let case = |x: Class, supply: i64| {
        B::default()
            .stock("x", x)
            .ext(1, "x", supply)
            .stock("y", F)
            .conv(2, "x", 1, "y", 1, 4)
            .conv(3, "x", 1, "y", 2, 4)
            .draw(4, "y", 5)
    };
    // Claim: least I with x_2 + 2 x_3 ≥ 5: I = 4 gives [2, 2] → 6; I = 3 gives [2, 1] → 4.
    let b = case(N, 9);
    let f = b.solve();
    let y = f.stocks["y"];
    assert_eq!(
        (y.claim, y.granted, y.production, y.discard, y.net),
        (4, 4, 6, 1, 0)
    );
    conserves(&b.0, &f);
    // Short: X empty producing 3: granted 3, output 4, net −1, no discard.
    let b = case(E, 3);
    let f = b.solve();
    let y = f.stocks["y"];
    assert_eq!(
        (y.claim, y.granted, y.production, y.discard, y.net),
        (4, 3, 4, 0, -1)
    );
    conserves(&b.0, &f);
}

#[test]
fn a_tie_at_an_empty_stock_goes_to_the_lowest_claimant() {
    // R2's Y/Z case: X has one gram for two products wanting it; y is the lower resource.
    let b = B::default()
        .stock("x", E)
        .ext(1, "x", 1)
        .stock("y", N)
        .conv(9, "x", 1, "y", 1, 1)
        .stock("z", N)
        .conv(8, "x", 1, "z", 1, 1);
    let f = b.solve();
    assert_eq!((f.stocks["y"].granted, f.stocks["z"].granted), (1, 0));
    // Draws come before products, and among draws the lowest id.
    let f = b.clone().draw(7, "x", 1).draw(6, "x", 1).solve();
    assert_eq!(f.draws[&(6, "x")], 1);
    assert_eq!(f.draws[&(7, "x")], 0);
    assert_eq!(f.stocks["y"].granted, 0);
}

#[test]
fn the_input_order_of_buildings_never_matters() {
    let b = per_building_case(F, false);
    let mut reversed = b.0.clone();
    reversed.converters.reverse();
    reversed.draws.reverse();
    reversed.extractors.reverse();
    assert_eq!(solve(&reversed).unwrap(), b.solve());
}

#[test]
fn networks_outside_the_model_are_refused() {
    let two_inputs = B::default()
        .stock("x", N)
        .stock("w", N)
        .stock("y", N)
        .conv(1, "x", 1, "y", 1, 1)
        .conv(2, "w", 1, "y", 1, 1);
    assert!(matches!(solve(&two_inputs.0), Err(ForestError::NotAForest(m)) if m.contains("both")));
    let mixed = B::default()
        .stock("x", N)
        .stock("y", N)
        .ext(1, "y", 1)
        .conv(2, "x", 1, "y", 1, 1);
    assert!(matches!(solve(&mixed.0), Err(ForestError::NotAForest(_))));
    let cycle = B::default()
        .stock("x", N)
        .stock("y", N)
        .conv(1, "x", 1, "y", 1, 1)
        .conv(2, "y", 1, "x", 1, 1);
    assert!(matches!(solve(&cycle.0), Err(ForestError::NotAForest(m)) if m.contains("cycle")));
    // review-r1 R1-2: a building id twice, across roles too, or a draw twice.
    let twice = B::default().stock("x", N).ext(1, "x", 1).ext(1, "x", 2);
    assert!(matches!(solve(&twice.0), Err(ForestError::Invalid(m)) if m.contains("twice")));
    let across = B::default()
        .stock("x", N)
        .stock("y", N)
        .ext(1, "x", 1)
        .conv(1, "x", 1, "y", 1, 1);
    assert!(matches!(solve(&across.0), Err(ForestError::Invalid(m)) if m.contains("twice")));
    let draw_twice = B::default().stock("x", N).draw(7, "x", 1).draw(7, "x", 2);
    assert!(matches!(solve(&draw_twice.0), Err(ForestError::Invalid(m)) if m.contains("twice")));
    let two_resources = B::default()
        .stock("x", N)
        .stock("y", N)
        .draw(7, "x", 1)
        .draw(7, "y", 2);
    assert!(solve(&two_resources.0).is_ok());
    let unknown = B::default().stock("x", N).draw(1, "y", 1);
    assert!(matches!(solve(&unknown.0), Err(ForestError::NoStock(_))));
    let batch = B::default()
        .stock("x", N)
        .stock("y", N)
        .conv(1, "x", 0, "y", 1, 1);
    assert!(matches!(solve(&batch.0), Err(ForestError::Invalid(_))));
}

#[test]
fn extreme_rates_overflow_as_errors() {
    let b = B::default()
        .stock("x", N)
        .draw(1, "x", i64::MAX)
        .draw(2, "x", 1);
    assert_eq!(solve(&b.0), Err(ForestError::Overflow("draw demand")));
    let b = B::default()
        .stock("x", E)
        .ext(1, "x", i64::MAX)
        .stock("y", N)
        .conv(2, "x", 1, "y", 3, i64::MAX);
    assert_eq!(solve(&b.0), Err(ForestError::Overflow("converter output")));
}

// --- The allocation oracle: an independent, naive solver ---

/// Max-min fair split, one gram at a time: each gram to the open claimant holding least, ties
/// to the earliest. Shares no code with `even_split`.
fn naive_split(supply: i64, claims: &[i64]) -> Vec<i64> {
    let mut got = vec![0; claims.len()];
    for _ in 0..supply.max(0) {
        let next = (0..claims.len())
            .filter(|&i| got[i] < claims[i])
            .min_by_key(|&i| (got[i], i));
        match next {
            Some(i) => got[i] += 1,
            None => break,
        }
    }
    got
}

/// Solves by the definitions, with no shared code: a recursive claim, a linear-scan least
/// sufficient input, and gram-by-gram splits. Only for small rates.
fn naive_solve(n: &Network<R>) -> Flows<R> {
    let convs_of = |r: R| -> Vec<Converter<R>> {
        let mut v: Vec<_> = n
            .converters
            .iter()
            .copied()
            .filter(|c| c.output == r)
            .collect();
        v.sort_by_key(|c| c.id);
        v
    };
    let products_of = |r: R| -> Vec<R> {
        n.stocks
            .keys()
            .copied()
            .filter(|p| convs_of(*p).first().is_some_and(|c| c.input == r))
            .collect()
    };
    let draws_of = |r: R| -> Vec<Draw<R>> {
        let mut v: Vec<_> = n
            .draws
            .iter()
            .copied()
            .filter(|d| d.resource == r)
            .collect();
        v.sort_by_key(|d| d.id);
        v
    };
    let output = |r: R, input: i64| -> (Vec<i64>, i64) {
        let cs = convs_of(r);
        let x = naive_split(
            input,
            &cs.iter()
                .map(|c| c.rated_intake_g_per_h)
                .collect::<Vec<_>>(),
        );
        let o = x.iter().zip(&cs).map(|(xi, c)| xi * c.b / c.a).sum();
        (x, o)
    };
    fn claim(
        r: R,
        n: &Network<R>,
        convs_of: &dyn Fn(R) -> Vec<Converter<R>>,
        products_of: &dyn Fn(R) -> Vec<R>,
        draws_of: &dyn Fn(R) -> Vec<Draw<R>>,
        output: &dyn Fn(R, i64) -> (Vec<i64>, i64),
    ) -> (i64, i64) {
        let demand: i64 = draws_of(r).iter().map(|d| d.rated_g_per_h).sum::<i64>()
            + products_of(r)
                .iter()
                .map(|p| claim(p, n, convs_of, products_of, draws_of, output).1)
                .sum::<i64>();
        let rated: i64 = convs_of(r).iter().map(|c| c.rated_intake_g_per_h).sum();
        let c = if n.stocks[&r] == F {
            (0..=rated)
                .find(|&i| output(r, i).1 >= demand)
                .unwrap_or(rated)
        } else {
            rated
        };
        (demand, c)
    }
    let claim_of = |r: R| claim(r, n, &convs_of, &products_of, &draws_of, &output);
    let mut f = Flows {
        stocks: BTreeMap::new(),
        extractors: BTreeMap::new(),
        converters: BTreeMap::new(),
        draws: BTreeMap::new(),
    };
    // Top-down from the roots, carrying each product's grant.
    #[allow(clippy::too_many_arguments)]
    fn visit(
        r: R,
        granted: i64,
        n: &Network<R>,
        f: &mut Flows<R>,
        convs_of: &dyn Fn(R) -> Vec<Converter<R>>,
        products_of: &dyn Fn(R) -> Vec<R>,
        draws_of: &dyn Fn(R) -> Vec<Draw<R>>,
        output: &dyn Fn(R, i64) -> (Vec<i64>, i64),
        claim_of: &dyn Fn(R) -> (i64, i64),
    ) {
        let (demand, claim) = claim_of(r);
        let class = n.stocks[&r];
        let cs = convs_of(r);
        let production = if cs.is_empty() {
            let mut es: Vec<_> = n.extractors.iter().filter(|e| e.resource == r).collect();
            es.sort_by_key(|e| e.id);
            let rated: i64 = es.iter().map(|e| e.rated_g_per_h).sum();
            let actual = if class == F { rated.min(demand) } else { rated };
            let shares = naive_split(
                actual,
                &es.iter().map(|e| e.rated_g_per_h).collect::<Vec<_>>(),
            );
            for (e, s) in es.iter().zip(shares) {
                f.extractors.insert(e.id, s);
            }
            actual
        } else {
            let (x, o) = output(r, granted);
            for (c, xi) in cs.iter().zip(x) {
                f.converters.insert(
                    c.id,
                    ConverterFlow {
                        intake: xi,
                        output: xi * c.b / c.a,
                    },
                );
            }
            o
        };
        let ds = draws_of(r);
        let ps = products_of(r);
        let claims: Vec<i64> = ds
            .iter()
            .map(|d| d.rated_g_per_h)
            .chain(ps.iter().map(|p| claim_of(p).1))
            .collect();
        let grants = if class == E {
            naive_split(production, &claims)
        } else {
            claims
        };
        for (d, g) in ds.iter().zip(&grants) {
            f.draws.insert((d.id, r), *g);
        }
        let outflow: i64 = grants.iter().sum();
        let discard = if class == F {
            (production - demand).max(0)
        } else {
            0
        };
        f.stocks.insert(
            r,
            StockFlow {
                demand,
                claim: if cs.is_empty() { 0 } else { claim },
                granted: if cs.is_empty() { 0 } else { granted },
                production,
                outflow,
                discard,
                net: production - discard - outflow,
            },
        );
        for (p, g) in ps.iter().zip(&grants[ds.len()..]) {
            visit(
                p,
                *g,
                n,
                f,
                convs_of,
                products_of,
                draws_of,
                output,
                claim_of,
            );
        }
    }
    for r in n.stocks.keys().copied() {
        if convs_of(r).is_empty() {
            visit(
                r,
                0,
                n,
                &mut f,
                &convs_of,
                &products_of,
                &draws_of,
                &output,
                &claim_of,
            );
        }
    }
    f
}

#[test]
fn the_oracle_agrees_on_the_named_cases() {
    for b in [
        per_building_case(F, false),
        per_building_case(N, true),
        B::default()
            .stock("x", E)
            .ext(1, "x", 1)
            .stock("y", F)
            .conv(2, "x", 1, "y", 2, 5)
            .draw(3, "y", 3),
    ] {
        assert_eq!(b.solve(), naive_solve(&b.0));
    }
}

// --- The port of sim/forest.py ---

const NAMES: [R; 5] = ["r0", "r1", "r2", "r3", "r4"];

/// A random forest as `sim/forest.py`'s `rnd` makes one: 2 to 5 resources, each a root
/// (extracted, 1 to 20 g/h) or converted from an earlier one by 1 to 3 recipes across five
/// ratios, with 0 to 2 draws of 1 to 8 g/h and a cap of 3 to 30.
#[derive(Debug, Clone)]
struct Inst {
    caps: Vec<i64>,
    parents: Vec<Option<usize>>,
    ext: Vec<i64>,
    convs: Vec<Vec<(i64, i64, i64)>>,
    draws: Vec<Vec<i64>>,
}

fn inst() -> impl Strategy<Value = (Inst, Vec<i64>)> {
    inst_scaled(1, 3, 30)
}

/// `scale` multiplies the rate ranges, and caps run from `min_cap` to `cap`: (1, 3, 30) is the
/// sim's own.
fn inst_scaled(scale: i64, min_cap: i64, cap: i64) -> impl Strategy<Value = (Inst, Vec<i64>)> {
    (2usize..=5)
        .prop_flat_map(move |n| {
            (0..n)
                .map(move |i| {
                    let parent = if i == 0 {
                        Just(None).boxed()
                    } else {
                        prop_oneof![1 => Just(None), 4 => (0..i).prop_map(Some)].boxed()
                    };
                    (
                        min_cap..=cap,
                        parent,
                        1i64..=20 * scale,
                        proptest::collection::vec(
                            (
                                prop_oneof![
                                    Just((1, 1)),
                                    Just((1, 2)),
                                    Just((2, 1)),
                                    Just((3, 2)),
                                    Just((2, 3))
                                ],
                                1i64..=6 * scale,
                            ),
                            1..=3,
                        ),
                        proptest::collection::vec(1i64..=8 * scale, 0..=2),
                    )
                })
                .collect::<Vec<_>>()
        })
        .prop_flat_map(|res| {
            let caps: Vec<i64> = res.iter().map(|r| r.0).collect();
            let amounts: Vec<_> = caps.iter().map(|&c| 0i64..=c).collect();
            let inst = Inst {
                caps,
                parents: res.iter().map(|r| r.1).collect(),
                ext: res.iter().map(|r| r.2).collect(),
                convs: res
                    .iter()
                    .map(|r| r.3.iter().map(|&((a, b), k)| (a, b, a * k)).collect())
                    .collect(),
                draws: res.iter().map(|r| r.4.clone()).collect(),
            };
            (Just(inst), amounts)
        })
}

impl Inst {
    fn network(&self, classes: &[Class]) -> Network<R> {
        let mut b = B::default();
        let mut id = 100;
        for i in 0..self.caps.len() {
            b = b.stock(NAMES[i], classes[i]);
            match self.parents[i] {
                None => {
                    b = b.ext(id, NAMES[i], self.ext[i]);
                    id += 1;
                }
                Some(p) => {
                    for &(a, bb, rated) in &self.convs[i] {
                        b = b.conv(id, NAMES[p], a, NAMES[i], bb, rated);
                        id += 1;
                    }
                }
            }
            for &d in &self.draws[i] {
                b = b.draw(id, NAMES[i], d);
                id += 1;
            }
        }
        b.0
    }

    /// Each stock's influence set: its ancestors, the siblings of itself and of its ancestors
    /// (PROPOSAL §2.4, "A bound on crossings"), and its descendants.
    fn influence(&self, i: usize) -> Vec<usize> {
        let mut set = BTreeSet::new();
        let mut at = Some(i);
        while let Some(x) = at {
            if let Some(p) = self.parents[x] {
                for s in 0..self.caps.len() {
                    if s != x && self.parents[s] == Some(p) {
                        set.insert(s);
                    }
                }
            }
            if x != i {
                set.insert(x);
            }
            at = self.parents[x];
        }
        // And its descendants: a product's full join lowers its claim, which raises its input's
        // own net (pr2a/influence-set-finding.md; §2.4 as first written left them out).
        let mut stack = vec![i];
        while let Some(x) = stack.pop() {
            for c in 0..self.caps.len() {
                if self.parents[c] == Some(x) && set.insert(c) {
                    stack.push(c);
                }
            }
        }
        set.into_iter().collect()
    }
}

/// An exact rational, for the advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Q(i128, i128);

impl Q {
    fn new(n: i128, d: i128) -> Self {
        fn gcd(a: i128, b: i128) -> i128 {
            if b == 0 { a.abs() } else { gcd(b, a % b) }
        }
        let g = gcd(n, d).max(1);
        let s = if d < 0 { -1 } else { 1 };
        Q(s * n / g, s * d / g)
    }
    fn int(n: i64) -> Self {
        Q(i128::from(n), 1)
    }
    fn add(self, o: Q) -> Q {
        Q::new(self.0 * o.1 + o.0 * self.1, self.1 * o.1)
    }
    fn mul(self, o: Q) -> Q {
        Q::new(self.0 * o.0, self.1 * o.1)
    }
    fn div(self, o: Q) -> Q {
        Q::new(self.0 * o.1, self.1 * o.0)
    }
    fn lt(self, o: Q) -> bool {
        self.0 * o.1 < o.0 * self.1
    }
}

fn classes(inst: &Inst, amounts: &[Q]) -> Vec<Class> {
    amounts
        .iter()
        .zip(&inst.caps)
        .map(|(a, &c)| {
            if !Q::int(0).lt(*a) {
                E
            } else if !a.lt(Q::int(c)) {
                F
            } else {
                N
            }
        })
        .collect()
}

/// The allocation: every converter's and draw's rate.
fn allocation(f: &Flows<R>) -> (BTreeMap<u64, ConverterFlow>, BTreeMap<(u64, R), i64>) {
    (f.converters.clone(), f.draws.clone())
}

/// Advances `inst` from `amounts` up to 1,000 h, solving at every join as `sim/forest.py`'s
/// `run` does. At every solve it checks the oracle, conservation and consistency (each stock
/// leaving its bound, and every subset of up to 3 of them, classed Normal gives the same
/// allocation). Returns each stock's joins.
/// One solve with every check: the oracle (at small rates), conservation, and consistency when
/// each leaving stock, and every subset of up to 3 of them, is classed Normal. Returns the nets.
fn checked_solve(inst: &Inst, cls: &[Class]) -> Result<Vec<i64>, TestCaseError> {
    let n = inst.caps.len();
    let net = inst.network(cls);
    let f = solve(&net).map_err(|e| TestCaseError::fail(e.to_string()))?;
    // The naive oracle splits a gram at a time: only for small rates.
    if inst
        .ext
        .iter()
        .chain(inst.draws.iter().flatten())
        .all(|&r| r <= 1_000)
        && inst.convs.iter().flatten().all(|c| c.2 <= 1_000)
    {
        prop_assert_eq!(&f, &naive_solve(&net), "the oracle");
    }
    conserves(&net, &f);
    definitions_hold(&net, &f)?;
    let nets: Vec<i64> = (0..n).map(|i| f.stocks[NAMES[i]].net).collect();
    let leaving: Vec<usize> = (0..n)
        .filter(|&i| (cls[i] == E && nets[i] > 0) || (cls[i] == F && nets[i] < 0))
        .collect();
    for mask in 1u32..(1 << leaving.len()) {
        if mask.count_ones() > 3 {
            continue;
        }
        let mut c2 = cls.to_vec();
        for (k, &i) in leaving.iter().enumerate() {
            if mask & (1 << k) != 0 {
                c2[i] = N;
            }
        }
        let g = solve(&inst.network(&c2)).unwrap();
        prop_assert_eq!(
            allocation(&g),
            allocation(&f),
            "consistency, leaving {:?}",
            c2
        );
    }
    Ok(nets)
}

/// The same advance as the engine's: each stock is a [`Quantity`], moved by the engine's own
/// crossing arithmetic (`rising_crossing` and `falling_crossing`, the first millisecond the read
/// reaches the bound) and snapped there as the solver's `bring` does. For large rates, where
/// exact rationals overflow. Returns each join as (time, stock).
fn advance_ms(inst: &Inst, start: &[i64]) -> Result<Vec<(i64, usize)>, TestCaseError> {
    use crate::quantity::{MS_PER_HOUR, Quantity};
    let n = inst.caps.len();
    let mut stocks: Vec<Quantity> = start.iter().map(|&a| Quantity::new(a, 0, 0)).collect();
    let mut t = 0i64;
    let end = 1000 * MS_PER_HOUR;
    let mut joins = Vec::new();
    let fail = |e: crate::quantity::QuantityError| TestCaseError::fail(e.to_string());
    for _ in 0..400 {
        let cls: Vec<Class> = (0..n)
            .map(|i| Class::of(stocks[i].value_at(t).unwrap(), inst.caps[i]))
            .collect();
        let nets = checked_solve(inst, &cls)?;
        let mut next: Option<(i64, Vec<usize>)> = None;
        for i in 0..n {
            stocks[i] = stocks[i].with_rate(t, nets[i]).map_err(fail)?;
            let at = match nets[i].signum() {
                1 if cls[i] != F => stocks[i].rising_crossing(inst.caps[i]).map_err(fail)?,
                -1 if cls[i] != E => stocks[i].falling_crossing(0).map_err(fail)?,
                _ => None,
            };
            if let Some(at) = at {
                match &mut next {
                    Some((best, v)) if at == *best => v.push(i),
                    Some((best, _)) if at > *best => {}
                    _ => next = Some((at, vec![i])),
                }
            }
        }
        let Some((at, crossing)) = next else {
            return Ok(joins);
        };
        if at > end {
            return Ok(joins);
        }
        prop_assert!(at > t, "a crossing at {} is not after {}", at, t);
        t = at;
        for i in crossing {
            let bound = if nets[i] > 0 { inst.caps[i] } else { 0 };
            stocks[i] = stocks[i].snapped(bound, t).map_err(fail)?;
            joins.push((t, i));
        }
    }
    Err(TestCaseError::fail("more than 400 joins: a loop"))
}

/// Joins per stock.
fn counts(n: usize, joins: &[(i64, usize)]) -> Vec<usize> {
    let mut c = vec![0; n];
    for &(_, i) in joins {
        c[i] += 1;
    }
    c
}

fn advance(inst: &Inst, start: &[i64]) -> Result<Vec<usize>, TestCaseError> {
    let n = inst.caps.len();
    let mut amounts: Vec<Q> = start.iter().map(|&a| Q::int(a)).collect();
    let mut t = Q::int(0);
    let end = Q::int(1000);
    let mut joins = vec![0usize; n];
    for _ in 0..400 {
        let cls = classes(inst, &amounts);
        let nets = checked_solve(inst, &cls)?;
        let mut next: Option<(Q, usize)> = None;
        for i in 0..n {
            let dt = if nets[i] < 0 && Q::int(0).lt(amounts[i]) {
                Some(amounts[i].div(Q::int(-nets[i])))
            } else if nets[i] > 0 && amounts[i].lt(Q::int(inst.caps[i])) {
                Some(
                    Q::int(inst.caps[i])
                        .add(amounts[i].mul(Q::int(-1)))
                        .div(Q::int(nets[i])),
                )
            } else {
                None
            };
            if let Some(dt) = dt
                && next.is_none_or(|(best, _)| dt.lt(best))
            {
                next = Some((dt, i));
            }
        }
        let Some((dt, _)) = next else {
            return Ok(joins);
        };
        if end.lt(t.add(dt)) {
            return Ok(joins);
        }
        t = t.add(dt);
        for i in 0..n {
            amounts[i] = amounts[i].add(Q::int(nets[i]).mul(dt));
        }
        // Every stock reaching a bound at this instant joins it.
        for i in 0..n {
            let at_bound = amounts[i] == Q::int(0) || amounts[i] == Q::int(inst.caps[i]);
            let was = cls[i];
            let now = classes(inst, &amounts)[i];
            if at_bound && now != was && nets[i] != 0 {
                joins[i] += 1;
            }
        }
    }
    Err(TestCaseError::fail("more than 400 joins: a loop"))
}

/// Fixed seeds, so CI runs the same forests every time (RULING-11). CI sets `FOREST_CASES` to
/// 30,000 (ci.yml); the local default is 3,000. `FOREST_SEED` picks another seed.
fn config() -> proptest::test_runner::Config {
    fn env<T: std::str::FromStr>(k: &str) -> Option<T> {
        std::env::var(k).ok().and_then(|v| v.parse().ok())
    }
    proptest::test_runner::Config {
        cases: env("FOREST_CASES").unwrap_or(3000),
        rng_seed: proptest::test_runner::RngSeed::Fixed(
            env("FOREST_SEED").unwrap_or(0x0f0e_57f0_0000_0001),
        ),
        failure_persistence: None,
        ..proptest::test_runner::Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// The sim's claims, in Rust: on random forests, solving matches the oracle and conserves at
    /// every join, the allocation is consistent, nothing loops, and each stock's joins stay
    /// within the influence-set bound: at most 1 + the joins of its influence set.
    #[test]
    fn random_forests_advance_within_the_influence_set_bound((inst, amounts) in inst()) {
        within_bound(&inst, &advance(&inst, &amounts)?)?;
    }

    /// The same at large rates over small and large caps: rates up to a million times the sim's
    /// (tens of tonnes an hour), caps from 1 g, so crossings are milliseconds apart.
    #[test]
    fn large_rates_and_small_caps_stay_within_the_bound((inst, amounts) in inst_scaled(1_000_000, 1, 1_000_000)) {
        within_bound(&inst, &counts(inst.caps.len(), &advance_ms(&inst, &amounts)?))?;
    }
}

/// Each stock's joins stay within 1 + the joins of its influence set.
fn within_bound(inst: &Inst, joins: &[usize]) -> Result<(), TestCaseError> {
    {
        for i in 0..inst.caps.len() {
            let bound = 1 + inst.influence(i).iter().map(|&j| joins[j]).sum::<usize>();
            prop_assert!(
                joins[i] <= bound,
                "stock {} joined {} times, bound {}: {:?}",
                i,
                joins[i],
                bound,
                joins
            );
        }
    }
    Ok(())
}

/// Why descendants are in the influence set: the minimal case proptest found against §2.4's
/// set as first written. r0 (a root, so with no ancestors or siblings) drains and joins empty;
/// its child r1 then fills and joins full, its claim drops from 12 to 1, r0's net turns +1, and
/// r0 fills and joins full: two joins, once r1's join is counted.
#[test]
fn a_products_full_join_refills_its_input() {
    let inst = Inst {
        caps: vec![3, 3, 17],
        parents: vec![None, Some(0), Some(0)],
        ext: vec![6, 1, 5],
        convs: vec![vec![(1, 1, 1)], vec![(2, 3, 12)], vec![(2, 3, 4)]],
        draws: vec![vec![], vec![1], vec![6]],
    };
    let joins = advance(&inst, &[1, 0, 0]).unwrap();
    assert_eq!(joins, vec![2, 1, 0]);
    // The engine's integer-millisecond advance sees the same joins.
    assert_eq!(
        counts(3, &advance_ms(&inst, &[1, 0, 0]).unwrap()),
        vec![2, 1, 0]
    );
    assert_eq!(inst.influence(0), vec![1, 2]);
}

/// R2's case on 3ec2686: 1 g falling at 1 g/h reads 0 at the first millisecond (the read floors),
/// not after an hour. The advance takes the engine's crossing, so it joins at t = 1 ms.
#[test]
fn a_falling_gram_joins_at_the_first_millisecond() {
    // r0 is extracted at 1 g/h and holds 1 g; its product r1 (1 -> 1, rated 2) draws 2 g/h of it.
    let inst = Inst {
        caps: vec![10, 10],
        parents: vec![None, Some(0)],
        ext: vec![1, 0],
        convs: vec![vec![], vec![(1, 1, 2)]],
        draws: vec![vec![], vec![]],
    };
    let joins = advance_ms(&inst, &[1, 0]).unwrap();
    assert_eq!(joins.first(), Some(&(1, 0)), "{joins:?}");
}

/// R2 on fe5a3c9: random caps from 1 g may never draw the endpoint, so a 1 g cap is pinned. A
/// 1 g stock fills and drains a gram at a time at large rates, on the engine's crossings, and
/// stays within the bound.
#[test]
fn a_one_gram_cap_stays_within_the_bound() {
    // r0 extracted at 3,000,000 g/h; r1 (1 -> 1, rated 2,000,000) with a 1 g cap feeds a draw of
    // 1,500,000 g/h; r0 also has a draw of 500,000 g/h.
    let inst = Inst {
        caps: vec![1, 1],
        parents: vec![None, Some(0)],
        ext: vec![3_000_000, 0],
        convs: vec![vec![], vec![(1, 1, 2_000_000)]],
        draws: vec![vec![500_000], vec![1_500_000]],
    };
    for start in [[0, 0], [1, 0], [0, 1], [1, 1]] {
        let joins = advance_ms(&inst, &start).unwrap();
        within_bound(&inst, &counts(2, &joins)).unwrap();
    }
}
