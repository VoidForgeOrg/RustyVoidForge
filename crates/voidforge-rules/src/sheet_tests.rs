//! Tests of the balance sheet (slice 73 PR 2, D-095), against the layout in the slice's
//! DESIGN.md §1. The reference is `rules/test_extra`: a cost in two resources and a three-step
//! chain.

use std::path::Path;

use super::tests::V0_SET;
use super::*;
use crate::sheet::{self, sheet};

const HASH: &str = "0123456789abcdef";

fn test_extra() -> Catalog {
    load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/test_extra"))
        .unwrap()
        .catalog
}

/// `rules/v0/` with one edit in one file, as a catalog.
fn v0_edited(file: &str, old: &str, new: &str) -> Catalog {
    let files: Vec<(&str, String)> = V0_SET
        .iter()
        .map(|(n, t)| {
            let t = if *n == file {
                assert_eq!(t.matches(old).count(), 1, "the anchor occurs once: {old}");
                t.replacen(old, new, 1)
            } else {
                (*t).to_owned()
            };
            (*n, t)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
    catalog_from_files(&borrowed, None).unwrap()
}

#[test]
fn the_reference_sheet_is_the_designs() {
    let expected = "\
Rules test_extra (version 0) · rules/test_extra · hash 0123456789ab
8 slots per planet · 1,000 points per planet held

RESOURCES
Resource     Id               Cap  Score       Made by   Used by
Iron ore     iron_ore    10,000 t  1 per 10 t  Drill     Refinery
Iron ingots  iron_ingot   5,000 t  2 per 10 t  Refinery  Foundry; every cost
Steel        steel        2,000 t  5 per 10 t  Foundry   cost of Hauler

BUILDINGS
Building  Id        Cost            Build      Draw  Demolish  Score  Role
Drill     drill     150 t ingots      3 h    50 t/h       1 h    100  mines 10 t/h ore
Refinery  refinery  250 t ingots      4 h  62.5 t/h       1 h    150  turns 8 t/h ore into 16 t/h ingots
Foundry   foundry   200 t ingots      4 h    50 t/h       1 h    120  turns 10 t/h ingots into 5 t/h steel
Shipyard  shipyard  1,200 t ingots   12 h   100 t/h       2 h    500  builds 3 ships at once

SHIPS
Ship          Id            Cost                        Build              Draw   Speed     Hold  Score  Colonizes
Colony Ship   colony_ship   800 t ingots                 10 h            80 t/h  10 u/h        -    400  yes
Cargo Vessel  cargo_vessel  300 t ingots                  4 h            75 t/h  15 u/h    500 t    150  -
Hauler        hauler        900 t ingots + 100 t steel    8 h  112.5 + 12.5 t/h   8 u/h  2,000 t    350  -

CHAINS (one building each; balanced = the fewest whole buildings that leave nothing over)
ore → ingots → steel
  Drill 10 t/h ore → Refinery 8 t/h ore into 16 t/h ingots → Foundry 10 t/h ingots into 5 t/h steel
  balanced: Drill 4 : Refinery 5 : Foundry 8

HOMEWORLD
Starts with 1 Drill, 1 Refinery · 2,000 t ore, 1,500 t ingots · 2 of 8 slots used
Net per hour: ore +2 t/h, ingots +16 t/h, steel 0 t/h

Kind          Cost                        Homeworld time
Drill         150 t ingots                9.4 h
Refinery      250 t ingots                15.6 h
Foundry       200 t ingots                12.5 h
Shipyard      1,200 t ingots              75 h
Colony Ship   800 t ingots                50 h
Cargo Vessel  300 t ingots                18.8 h
Hauler        900 t ingots + 100 t steel  never: the homeworld makes no steel
Homeworld time: the cost ÷ the homeworld's net output of it, at the start; the slowest resource decides.
";
    let got = sheet(&test_extra(), "rules/test_extra", HASH, false);
    assert_eq!(got, expected, "\n{got}");
    // v0 and test_extra fit in 120 columns (DESIGN §1.2).
    assert!(got.lines().all(|l| l.chars().count() <= 120), "{got}");
}

#[test]
fn the_markdown_sheet_has_the_same_values_as_gfm_tables() {
    let md = sheet(&test_extra(), "rules/test_extra", HASH, true);
    for heading in [
        "## Resources",
        "## Buildings",
        "## Ships",
        "## Chains",
        "## Homeworld",
    ] {
        assert!(md.contains(&format!("\n{heading}\n")), "{heading}: {md}");
    }
    assert!(md.contains("| Building | Id | Cost | Build | Draw | Demolish | Score | Role |\n| --- | --- | --- | ---: | ---: | ---: | ---: | --- |\n"), "{md}");
    assert!(md.contains("| Hauler | hauler | 900 t ingots + 100 t steel | 8 h | 112.5 + 12.5 t/h | 8 u/h | 2,000 t | 350 | - |"), "{md}");
    assert!(md.contains("- ore → ingots → steel: Drill 10 t/h ore → Refinery 8 t/h ore into 16 t/h ingots → Foundry 10 t/h ingots into 5 t/h steel\n  - balanced: Drill 4 : Refinery 5 : Foundry 8\n"), "{md}");
    assert!(
        md.contains(
            "| Hauler | 900 t ingots + 100 t steel | never: the homeworld makes no steel |"
        ),
        "{md}"
    );
}

#[test]
fn a_set_with_nothing_mined_says_so_where_tom_looks() {
    // The Drill becomes a second yard: nothing mines ore, so nothing feeds the Refinery.
    let c = v0_edited(
        "buildings.toml",
        "extractor = { extracts = \"10 t/h of iron_ore\" }",
        "shipyard = { parallel_builds = 1 }",
    );
    let s = sheet(&c, "x", HASH, false);
    assert!(
        s.contains("\nNo chains: nothing mines a resource.\n"),
        "{s}"
    );
    assert!(
        s.contains("Iron ore     iron_ore    10,000 t  1 per 10 t  nothing"),
        "{s}"
    );
    // The homeworld's Refinery still turns its 2,000 t of ore, so ingots have a net output.
    assert!(
        s.contains("Net per hour: ore -8 t/h, ingots +16 t/h"),
        "{s}"
    );
}

#[test]
fn a_resource_the_homeworld_consumes_faster_than_it_makes_is_no_net() {
    // A second Refinery at the start: 16 t/h of ore wanted, 10 t/h mined. The solver grants what
    // there is, so ore's net is the stock running down, and a cost in ore is never paid.
    let c = v0_edited(
        "rules.toml",
        "buildings = { drill = 1, refinery = 1 }",
        "buildings = { drill = 1, refinery = 2 }",
    );
    let c = Catalog {
        ships: c
            .ships
            .into_iter()
            .map(|(id, mut s)| {
                s.cost.insert(Id::new("iron_ore").unwrap(), 1_000_000);
                (id, s)
            })
            .collect(),
        ..c
    };
    let s = sheet(&c, "x", HASH, false);
    assert!(
        s.contains("Net per hour: ore -6 t/h, ingots +32 t/h"),
        "{s}"
    );
    assert!(s.contains("never: the homeworld makes no net ore"), "{s}");
    assert!(s.contains("Starts with 1 Drill, 2 Refineries"), "{s}");
    // A kind with no plural: name then count, never `2 Refinery`.
    let mut bare = v0_edited("buildings.toml", "plural = \"Refineries\"\n", "");
    bare.homeworld
        .buildings
        .insert(Id::new("refinery").unwrap(), 2);
    let s = sheet(&bare, "x", HASH, false);
    assert!(s.contains("Starts with 1 Drill, Refinery × 2"), "{s}");
}

#[test]
fn durations_and_masses_are_exact_in_the_authoring_units() {
    let c = v0_edited(
        "buildings.toml",
        "build_time = \"3 h\"",
        "build_time = \"90 min\"",
    );
    let s = sheet(&c, "x", HASH, false);
    // 150 t over 1 h 30 min: 100 t/h, exactly.
    let drill = s
        .lines()
        .find(|l| l.starts_with("Drill     drill"))
        .unwrap();
    assert!(drill.contains(" 1 h 30 min   100 t/h "), "{drill}");
}

#[test]
fn a_chain_past_99_buildings_shows_ratios_instead() {
    assert_eq!(
        sheet::balanced(&[(0, 10), (8, 16), (10, 5)]),
        sheet::Balance::Counts(vec![4, 5, 8])
    );
    // 101 t/h mined, 103 t/h taken: 103 : 101 would pass 99.
    assert_eq!(
        sheet::balanced(&[(0, 101), (103, 1)]),
        sheet::Balance::Ratios(vec![100, 98])
    );
}

#[test]
fn a_fast_sets_homeworld_time_is_never_zero() {
    let c = load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/v0-fast"))
        .unwrap()
        .catalog;
    let s = sheet(&c, "rules/v0-fast", HASH, false);
    // 3,600 times v0's rates: v0's 9.4 h for a Drill is 9.375 s, rounded up.
    let drill = s.lines().rfind(|l| l.starts_with("Drill ")).unwrap();
    assert!(drill.ends_with("150 t ingots    10 s"), "{drill}");
    let yard = s.lines().rfind(|l| l.starts_with("Shipyard ")).unwrap();
    assert!(
        yard.ends_with(" 1 min 15 s"),
        "75 s, in the Build column's style: {yard}"
    );
    assert!(
        !s.contains(" 0 h") && !s.contains(" 0 s") && !s.contains(" 0 min"),
        "{s}"
    );
}

/// R2 HIGH on #107: a long chain of near-prime rates once printed a wrong last ratio, because
/// saturating arithmetic clamped the fraction. Exact or nothing: it now says it can't be shown.
#[test]
fn a_balance_beyond_128_bits_is_never_clamped() {
    let p = [
        (1_000_000_007, 1_000_000_009),
        (1_000_000_033, 1_000_000_087),
        (1_000_000_093, 1_000_000_097),
        (1_000_000_103, 1_000_000_123),
        (1_000_000_181, 1_000_000_207),
    ];
    let mut steps = vec![
        (0, 10_000_000),
        (8_000_000, 16_000_000),
        (10_000_000, 5_000_000),
    ];
    steps.extend(p);
    assert_eq!(sheet::balanced(&steps), sheet::Balance::TooLarge);
    // Two of them still fit, and are exact: 5 t/h of steel into C0 at 1,000,000,007 g/h.
    let short: Vec<(i64, i64)> = steps.iter().copied().take(5).collect();
    match sheet::balanced(&short) {
        sheet::Balance::Ratios(r) => assert_eq!(r, vec![100, 125, 200, 1, 1]),
        other => panic!("{other:?}"),
    }
}

/// R2 on #107: the balance is the smallest whole counts giving every step's ratio, whatever the
/// rates' size, and "too large" only when those don't fit. Each chain is built from counts `c`
/// chosen first: step k makes `L·c(k+1)·r` and step k+1 takes `L·c(k)·r`, so `c` balances it, and
/// the answer is `c` divided by its gcd (or its ratios, past 99), never too large. `r` and `L`
/// are large and often prime, so an unreduced product would overflow.
#[test]
fn the_balance_is_the_smallest_exact_counts_for_any_chain() {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = |below: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % below
    };
    let big = [
        1_000_000_007_i64,
        1_000_000_009,
        999_999_937,
        2_147_483_647,
        1,
    ];
    for _ in 0..3_000 {
        let len = usize::try_from(next(8)).unwrap() + 2;
        let c: Vec<i64> = (0..len)
            .map(|_| i64::try_from(next(140)).unwrap() + 1)
            .collect();
        let mut steps: Vec<(i64, i64)> = Vec::new();
        let prev_out_for = |k: usize, steps: &mut Vec<(i64, i64)>, r: i64, l: i64| {
            // step k's output into step k+1, and step k+1's intake.
            let out = l * c[k + 1] * r;
            let intake = l * c[k] * r;
            if let Some(last) = steps.last_mut() {
                last.1 = out;
            }
            steps.push((intake, 0));
        };
        steps.push((0, 0));
        for k in 0..len - 1 {
            let r = big[usize::try_from(next(5)).unwrap()];
            let l = i64::try_from(next(3)).unwrap() + 1;
            prev_out_for(k, &mut steps, r, l);
        }
        if let Some(last) = steps.last_mut() {
            last.1 = 1;
        }
        let g = c.iter().fold(0, |g, n| gcd(g, *n));
        let want: Vec<u128> = c.iter().map(|n| u128::try_from(n / g).unwrap()).collect();
        let expected = if want.iter().all(|n| *n <= 99) {
            sheet::Balance::Counts(want)
        } else {
            let c0 = u128::try_from(c[0]).unwrap();
            sheet::Balance::Ratios(
                c.iter()
                    .map(|n| (200 * u128::try_from(*n).unwrap() + c0) / (2 * c0))
                    .collect(),
            )
        };
        assert_eq!(sheet::balanced(&steps), expected, "{c:?} {steps:?}");
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// R2's probe-round-overflow on #107: reduced counts of 1 : 2e18 : 2e36 fit 128 bits, but their
/// ratios' rounding doesn't. The sheet says only that it can't show them, never why.
#[test]
fn a_balance_it_cannot_show_says_so_and_claims_no_reason() {
    let two_e18: i64 = 2_000_000_000_000_000_000;
    let steps = [(0, two_e18), (1, two_e18), (1, 1)];
    assert_eq!(sheet::balanced(&steps), sheet::Balance::TooLarge);
    assert_eq!(sheet::TOO_LARGE, "balanced: too large to show exactly");
}
