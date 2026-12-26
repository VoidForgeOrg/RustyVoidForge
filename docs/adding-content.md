# Adding content: ships, buildings and resources

A rule set is a folder of TOML files: `rules/main/` is yours and `just serve`'s default. A new
ship, building or resource is one table in one of its files. You don't need to change any code or
tests. The server, the web, the bots and the replay all read the kinds from the set (slice 72,
D-088 to D-093).

`rules/v0/` is the game design's reference numbers, and the oracle and goldens hold it to them,
so leave it alone. `rules/test_extra/` is the worked example in this guide, written as a set: v0
plus Steel, a Foundry and a Hauler. `just smoke-extra` builds, loads, flies and shows them through
the web, and CI runs that on every change.

## The recipe

1. **Add the table** to `rules/main/ships.toml`, `buildings.toml` or `resources.toml` (the
   sections below list every field). An id is permanent once a universe uses it; names can change
   at any time.
2. **Check it:** `just rules-check rules/main`. It prints the set's hash, its ids by category and
   every value as it was read, or the first problem as `rules/main/ships.toml:18: ships.hauler.cost…`,
   a `file:line` your editor or terminal opens. A rule across entries (such as a recipe limit below)
   lists every entry involved, each at its own `file:line`.
   **See its balance:** `just rules-show` (`rules/main` by default; `--markdown` for a
   version to paste). It's the whole set at a glance:
   - every kind's cost, build time and draw per hour, and its role;
   - each production chain, with the fewest whole buildings that balance it;
   - the homeworld's net output at the start, and how many hours of it each kind costs.

   A resource that nothing makes or nothing uses says `nothing`. A cost the homeworld can't pay
   says `never`.
   **See it in the web:** with the stack up (`just up`), `just catalog` shows every resource,
   building and ship of `rules/main/` at http://localhost:8081/catalog, in the game's own words,
   without a universe. It works even after an edit that makes `just serve` refuse your old
   universe. It uses `just serve`'s ports, so stop one to run the other.
3. **Test:** `just test`. No test names your new kind or pins `rules/main/` to v0's values; they
   run on v0 and on sets of their own, and check only that `rules/main/` is valid and runs.
4. **Play it in a fresh universe.** Start the local stack first (`just up`). A universe is pinned
   to the rules it was made with. Once you've changed a gameplay value, `just serve` on your old
   universe refuses with "the rules changed: rules version 0 is pinned to …, but … is loaded". To
   start fresh, run `just seed-reset`, which drops and reseeds `voidforge_dev` and only that
   database, then `just serve`. Text changes alone (a `name`, `plural`, `short`, `description` or
   `order`) don't change the hash, so they never need a reset.

   `rules/main/` plays in real time, so a Foundry takes its 4 h to build. To watch new kinds work
   in seconds, run `just smoke-extra` with this guide's three kinds. It needs the stack started
   with the CI dex config (`DEX_CONFIG=config.ci.yaml just up`).

## Quantities

Every quantity is a string with a unit, and it converts exactly or the set is refused:

- masses: `g`, `kg`, `t`;
- durations: `ms`, `s`, `min`, `h`, `d`;
- rates: `"10 t/h"`;
- distances: `u` (world units), and speeds in `u/h`.

You can group digits in threes with commas or `_` (`"1,200 t"`), and write a decimal point
(`"1.5 t"`); `"2,5 t"` is refused. Counts and points (`score`, `order`, `parallel_builds`,
`slots`, `scoring.planet`) are plain numbers.

A cost is drawn evenly over its build time, so each resource's amount divided by the time must be
a whole number of grams per hour. For example, `900 t` over `8 h` is 112,500,000 g/h and passes;
`1 t` over `7 h` is refused, naming the field.

## Ids and names

- **An id** is the table's key: a lowercase letter, then up to 31 lowercase letters, digits or
  `_` (`hauler`, `deep_drill`). It's written into every event and snapshot, so it's permanent.
  Never rename or reuse one that a universe has seen.
- **`name`** is required, and it must be unique within its category: a player tells the kinds
  apart by name. **`plural`** is optional for ships and buildings and defaults to the name. **`short`** is
  optional for resources and also defaults to the name; it must be unique too, because the web
  writes "short of ore". **`description`** is optional. **`order`** sorts every list; ties go by
  id, and entries without an order come last.
- Write a name as the web shows it in a sentence: it's used as is ("a Foundry", "Foundry #12",
  "1 Hauler"). Give `plural` whenever the plural isn't the name, such as `"Foundries"` or
  `"Haulers"`. Where there's more than one of a kind, the web says "2 Foundries turn ingots into
  steel", and without a plural it would say "2 Foundry".

## A ship

```toml
[ships.hauler]
name = "Hauler"
plural = "Haulers"
description = "A slow freighter with a deep hold."
order = 30
cost = { iron_ingot = "900 t", steel = "100 t" }   # one or more resources
build_time = "8 h"
speed = "8 u/h"
cargo_capacity = "2,000 t"   # optional; without it the ship carries nothing
score = 350
# colonizes = true           # optional: it founds a colony and is used up; it can't have a hold
```

A ship does what its capabilities say. A ship that colonizes can fly Colonize. A ship with a hold
can carry cargo on Transport. Any ship can Move. A Shipyard builds every ship. A set needs at
least one colonizer, at least one ship with a hold and at least one building with the shipyard
role.

## A building

Each building has exactly one role:

```toml
[buildings.foundry]
name = "Foundry"
plural = "Foundries"
description = "Turns iron ingots into steel."
order = 25
cost = { iron_ingot = "200 t" }
build_time = "4 h"
demolition_time = "1 h"
score = 120
converter = { recipe = "2 iron_ingot -> 1 steel", speed = "10 t/h of iron_ingot" }   # makes 5 t/h
# or: extractor = { extracts = "10 t/h of iron_ore" }
# or: shipyard = { parallel_builds = 3 }
```

- **An extractor** mines one resource at a rate, as the Drill mines ore.
- **A converter** turns one resource into another by `recipe` (any whole-number ratio: `"3 iron_ore -> 4 iron_ingot"`). Its
  `speed` is measured on the input and must be whole batches per hour. When a stock runs short,
  it's split evenly between each product made from it and each build drawing on it. A product's
  share is then split evenly between the buildings making it. Two Refineries and a Smelter that
  makes something else from ore get a quarter, a quarter and a half of a short ore stock.
- **A shipyard** builds ships, up to `parallel_builds` at a time.

Some things are refused for now, each with a message that names it (RULING-7 and RULING-8): a
recipe with more than one input, a second recipe for a resource that takes a different input, a resource that is both
extracted and made, and a cycle of recipes. A second recipe from the **same** input is fine: a
Bloomery making ingots from ore beside the Refinery.

## A resource

```toml
[resources.steel]
name = "Steel"
short = "steel"
order = 30
planet_cap = "2,000 t"                  # storage on each planet
score = { points = 5, per = "10 t" }
```

A resource is useful once a building makes it (an extractor or a converter) or a cost uses it.
Each planet stores up to `planet_cap`. To start every homeworld with some, add it to `rules.toml`:

```toml
[homeworld]
buildings = { drill = 1, refinery = 1 }
stocks = { iron_ore = "2,000 t", iron_ingot = "1,500 t", steel = "100 t" }
```

## When it needs code

Data covers anything the existing roles and capabilities describe. Something new needs one change
in each layer:

- a new role (a building that repairs or scans), a new ship capability (combat), a new mission;
- multi-input recipes, or alternatives from different inputs (its own design slice, RULING-8).

The layers are:

1. the loader's field and its checks in `crates/voidforge-rules`;
2. the core logic, written once for the role, in `crates/voidforge-core`;
3. the web's copy in `crates/voidforge-web`;
4. a test.

## The proof

`rules/test_extra/` is this guide as a set, and `rules/test_extra_fast/` is the same set derived
with an hour of play in a second. It took no code and no change to any existing test.

- `just smoke-extra` serves `rules/test_extra_fast/`. The web walk builds a Foundry, waits for its
  steel, queues a Hauler (its cost is ingots and steel), loads the Hauler with steel and
  Transports it to a colony. Each step is checked against the API, and every page names the new
  kinds.
- The rules and server tests check that the set is v0 plus exactly those three kinds, and that
  `/rules` shows them field by field.
