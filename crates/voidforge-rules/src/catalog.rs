//! The catalog: a rule set as a directory of TOML files, keyed by ids (slice 72, D-088).
//!
//! [`parse_set`] reads the text of a set's files (the caller supplies it), merges the category
//! tables across files, converts every unit string exactly, and validates the result into a
//! [`Catalog`], or into a [`Derive`] when the set is derived from another. Ids are snake_case and
//! permanent; display strings (`name`, `short`, `plural`, `order`, `description`) are carried
//! but never reach the engine or the rules hash.

use std::collections::BTreeMap;

use serde::Deserialize;
use voidforge_core::rules::WorldgenSpec;

use crate::units;

/// A catalog id: `[a-z][a-z0-9_]{0,31}`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(String);

impl Id {
    /// Checks the id's form.
    pub fn new(text: &str) -> Result<Id, String> {
        let mut chars = text.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase());
        let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !first_ok || !rest_ok || text.len() > 32 {
            return Err(format!(
                "`{text}` is not an id: use a lowercase letter, then up to 31 lowercase letters, digits or _"
            ));
        }
        Ok(Id(text.to_owned()))
    }

    /// The id as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Text shown to players and never part of gameplay or the hash.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Display {
    pub name: String,
    pub short: Option<String>,
    pub plural: Option<String>,
    pub order: Option<i64>,
    pub description: String,
}

/// Points for a mass: `points` per `per_g` grams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MassScore {
    pub points: i64,
    pub per_g: i64,
}

/// A resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub display: Display,
    pub planet_cap_g: i64,
    pub score: MassScore,
}

/// What a building does: exactly one role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// Produces `resource` at `rate_g_per_h`.
    Extractor { resource: Id, rate_g_per_h: i64 },
    /// `a` grams of `input` become `b` grams of `output` (lowest terms); takes `intake_g_per_h`
    /// of input, a whole number of batches, so its output rate is exact.
    Converter {
        input: Id,
        a: i64,
        output: Id,
        b: i64,
        intake_g_per_h: i64,
    },
    /// Builds up to `parallel_builds` ships at once.
    Shipyard { parallel_builds: u32 },
}

/// A converter's output rate: `intake_g_per_h / a * b`, exact when the intake is a whole number
/// of batches. None when it doesn't divide or leaves 64 bits; validation refuses either, so on a
/// loaded catalog it is always Some (R1-1 on #104).
#[must_use]
pub fn converter_output_g_per_h(intake_g_per_h: i64, a: i64, b: i64) -> Option<i64> {
    if intake_g_per_h.checked_rem(a) != Some(0) {
        return None;
    }
    intake_g_per_h.checked_div(a)?.checked_mul(b)
}

/// A building kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Building {
    pub display: Display,
    /// Grams of each resource, drawn evenly over the build time.
    pub cost: BTreeMap<Id, i64>,
    pub build_time_ms: i64,
    pub demolition_time_ms: i64,
    pub score: i64,
    pub role: Role,
}

/// A ship kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ship {
    pub display: Display,
    pub cost: BTreeMap<Id, i64>,
    pub build_time_ms: i64,
    pub speed_du_per_h: i64,
    pub cargo_capacity_g: i64,
    /// Founds a colony and is consumed on use (D-027).
    pub colonizes: bool,
    pub score: i64,
}

/// A new player's homeworld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Homeworld {
    pub buildings: BTreeMap<Id, u32>,
    pub stocks: BTreeMap<Id, i64>,
}

/// A complete, validated rule set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub version: u32,
    /// The set's display name, such as `v0`.
    pub name: String,
    pub slots: u32,
    pub planet_score: i64,
    pub resources: BTreeMap<Id, Resource>,
    pub buildings: BTreeMap<Id, Building>,
    pub ships: BTreeMap<Id, Ship>,
    pub homeworld: Homeworld,
    pub worldgen: WorldgenSpec,
}

/// A set derived from another by a time scale (`v0-fast`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derive {
    pub version: u32,
    pub name: String,
    /// The sibling set it is derived from, such as `v0`.
    pub from: String,
    /// Rates and speeds are multiplied by it; durations are divided by it, exactly.
    pub time_scale: i64,
}

/// What a set's files describe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Set {
    Full(Catalog),
    Derived(Derive),
}

/// Why a set was refused: the file and line (when one applies) and the problem, with the field
/// named. A problem across entries lists each entry involved with its own file and line (slice 73
/// PR 1), so an editor or terminal can open every one.
#[derive(Debug, Clone, PartialEq, Eq, Default, thiserror::Error)]
pub struct CatalogError {
    pub file: Option<String>,
    /// The 1-based line in `file` of the field the problem names, or of its entry's table.
    pub line: Option<usize>,
    pub problem: String,
    /// The entries a cross-entry problem is about, such as every recipe into one resource.
    pub entries: Vec<Entry>,
}

/// One entry a problem involves: its path (`buildings.refinery`) and where it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub path: String,
    pub file: Option<String>,
    pub line: Option<usize>,
}

/// `file:line: ` or `file: ` or nothing: the form editors and terminals link.
fn place(file: Option<&String>, line: Option<usize>) -> String {
    match (file, line) {
        (Some(f), Some(l)) => format!("{f}:{l}: "),
        (Some(f), None) => format!("{f}: "),
        (None, _) => String::new(),
    }
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}{}",
            place(self.file.as_ref(), self.line),
            self.problem
        )?;
        for e in &self.entries {
            write!(f, "\n  {}{}", place(e.file.as_ref(), e.line), e.path)?;
        }
        Ok(())
    }
}

fn err(file: Option<&str>, problem: impl Into<String>) -> CatalogError {
    CatalogError {
        file: file.map(str::to_owned),
        problem: problem.into(),
        ..CatalogError::default()
    }
}

/// [`err`] about several entries, each a path such as `buildings.refinery`.
fn err_across(
    problem: impl Into<String>,
    entries: impl IntoIterator<Item = String>,
) -> CatalogError {
    CatalogError {
        problem: problem.into(),
        entries: entries
            .into_iter()
            .map(|path| Entry {
                path,
                ..Entry::default()
            })
            .collect(),
        ..CatalogError::default()
    }
}

// --- The file schema ---

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FileT {
    version: Option<u32>,
    name: Option<String>,
    derive: Option<DeriveT>,
    planet: Option<PlanetT>,
    homeworld: Option<HomeworldT>,
    scoring: Option<ScoringT>,
    worldgen: Option<WorldgenT>,
    resources: Option<BTreeMap<String, ResourceT>>,
    buildings: Option<BTreeMap<String, BuildingT>>,
    ships: Option<BTreeMap<String, ShipT>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeriveT {
    from: String,
    time_scale: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanetT {
    slots: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HomeworldT {
    buildings: BTreeMap<String, u32>,
    stocks: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScoringT {
    planet: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldgenT {
    planets_per_expected_player: u32,
    cube_size: String,
    min_planet_spacing: String,
    homeworld_min_spacing: String,
    homeworld_neighbor_radius: String,
    homeworld_min_neighbors: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScoreT {
    points: i64,
    per: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceT {
    name: String,
    short: Option<String>,
    order: Option<i64>,
    description: Option<String>,
    planet_cap: String,
    score: ScoreT,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtractorT {
    extracts: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConverterT {
    recipe: String,
    speed: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShipyardT {
    parallel_builds: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildingT {
    name: String,
    plural: Option<String>,
    order: Option<i64>,
    description: Option<String>,
    cost: BTreeMap<String, String>,
    build_time: String,
    demolition_time: String,
    score: i64,
    extractor: Option<ExtractorT>,
    converter: Option<ConverterT>,
    shipyard: Option<ShipyardT>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShipT {
    name: String,
    plural: Option<String>,
    order: Option<i64>,
    description: Option<String>,
    cost: BTreeMap<String, String>,
    build_time: String,
    speed: String,
    cargo_capacity: Option<String>,
    colonizes: Option<bool>,
    score: i64,
}

/// Remembers which file each table came from, for errors.
struct Sourced<T> {
    file: String,
    value: T,
}

/// One value that must appear in exactly one file.
fn single<T>(
    slot: &mut Option<Sourced<T>>,
    value: Option<T>,
    file: &str,
    what: &str,
) -> Result<(), CatalogError> {
    if let Some(value) = value {
        if let Some(earlier) = slot {
            return Err(err(
                Some(file),
                format!("`{what}` is also set in {}; set it once", earlier.file),
            ));
        }
        *slot = Some(Sourced {
            file: file.to_owned(),
            value,
        });
    }
    Ok(())
}

/// Merges a category's entries, refusing a duplicate id across files.
fn merge<T>(
    into: &mut BTreeMap<String, Sourced<T>>,
    entries: Option<BTreeMap<String, T>>,
    file: &str,
    category: &str,
) -> Result<(), CatalogError> {
    for (id, value) in entries.unwrap_or_default() {
        if let Some(earlier) = into.get(&id) {
            return Err(err(
                Some(file),
                format!("{category}.{id} is also defined in {}", earlier.file),
            ));
        }
        into.insert(
            id,
            Sourced {
                file: file.to_owned(),
                value,
            },
        );
    }
    Ok(())
}

/// Which file each table came from: `buildings.drill` (and `resources.<id>`, `ships.<id>`,
/// `planet`, `homeworld`, `scoring`, `worldgen`) to its file's name.
pub type Sources = BTreeMap<String, String>;

/// Parses and validates a set from its files: `(file name, text)` pairs, in any order.
pub fn parse_set(files: &[(&str, &str)]) -> Result<Set, CatalogError> {
    parse_set_sourced(files).map(|(set, _)| set)
}

/// [`parse_set`], with where each table came from, so a problem found later (by the engine's
/// `Rules::validate`) can name its file too. A derived set has no tables: its sources are empty.
pub fn parse_set_sourced(files: &[(&str, &str)]) -> Result<(Set, Sources), CatalogError> {
    parse_unplaced(files).map_err(|e| placed(e, files))
}

/// Gives a problem, and each entry it lists, its file and line, from the field path it names
/// (`ships.hauler.cost.steel: …`). A path no file holds keeps what it had.
pub(crate) fn placed(mut e: CatalogError, files: &[(&str, &str)]) -> CatalogError {
    // The leading path, bare or in backticks: `buildings.drill.cost: …`, `` `name` must … ``.
    let path = e
        .problem
        .trim_start_matches('`')
        .split([':', ' ', '`'])
        .next()
        .unwrap_or("")
        .to_owned();
    match e.file.as_deref() {
        Some(file) if e.line.is_none() => {
            if let Some((_, text)) = files.iter().find(|(n, _)| *n == file) {
                e.line = crate::locate::line_of(text, &path);
            }
        }
        Some(_) => {}
        None => {
            if let Some((file, line)) = crate::locate::find(files, &path) {
                e.file = Some(file.to_owned());
                e.line = Some(line);
            }
        }
    }
    for entry in &mut e.entries {
        if let Some((file, line)) = crate::locate::find(files, &entry.path) {
            entry.file = Some(file.to_owned());
            entry.line = Some(line);
        }
    }
    e
}

fn parse_unplaced(files: &[(&str, &str)]) -> Result<(Set, Sources), CatalogError> {
    if files.is_empty() {
        return Err(err(None, "the set has no .toml files"));
    }
    let mut version = None;
    let mut name = None;
    let mut derive = None;
    let mut planet = None;
    let mut homeworld = None;
    let mut scoring = None;
    let mut worldgen = None;
    let mut resources = BTreeMap::new();
    let mut buildings = BTreeMap::new();
    let mut ships = BTreeMap::new();
    let mut sorted: Vec<&(&str, &str)> = files.iter().collect();
    sorted.sort_by_key(|(file, _)| *file);
    for (file, text) in sorted {
        let parsed: FileT = toml::from_str(text).map_err(|e: toml::de::Error| CatalogError {
            file: Some((*file).to_owned()),
            line: e.span().map(|s| crate::locate::line_at(text, s.start)),
            problem: e.message().trim().to_owned(),
            ..CatalogError::default()
        })?;
        single(&mut version, parsed.version, file, "version")?;
        single(&mut name, parsed.name, file, "name")?;
        single(&mut derive, parsed.derive, file, "derive")?;
        single(&mut planet, parsed.planet, file, "planet")?;
        single(&mut homeworld, parsed.homeworld, file, "homeworld")?;
        single(&mut scoring, parsed.scoring, file, "scoring")?;
        single(&mut worldgen, parsed.worldgen, file, "worldgen")?;
        merge(&mut resources, parsed.resources, file, "resources")?;
        merge(&mut buildings, parsed.buildings, file, "buildings")?;
        merge(&mut ships, parsed.ships, file, "ships")?;
    }
    let required = |what: &str| err(None, format!("`{what}` is missing: set it in rules.toml"));
    let version = version.ok_or_else(|| required("version"))?.value;
    let name = name.ok_or_else(|| required("name"))?.value;
    if name.trim().is_empty() {
        return Err(err(None, "`name` must not be empty"));
    }

    if let Some(derive) = derive {
        let only = planet.is_none()
            && homeworld.is_none()
            && scoring.is_none()
            && worldgen.is_none()
            && resources.is_empty()
            && buildings.is_empty()
            && ships.is_empty();
        if !only {
            // Each table it shouldn't have, where it is (QA LOW-1 on #106).
            let extra = [
                ("planet", planet.is_some()),
                ("homeworld", homeworld.is_some()),
                ("scoring", scoring.is_some()),
                ("worldgen", worldgen.is_some()),
                ("resources", !resources.is_empty()),
                ("buildings", !buildings.is_empty()),
                ("ships", !ships.is_empty()),
            ]
            .into_iter()
            .filter(|(_, present)| *present)
            .map(|(table, _)| table.to_owned());
            return Err(CatalogError {
                file: Some(derive.file.clone()),
                ..err_across(
                    "a derived set has only `version`, `name` and `derive`; its values come from `derive.from`",
                    extra,
                )
            });
        }
        if derive.value.time_scale <= 0 {
            return Err(err(
                Some(&derive.file),
                "`derive.time_scale` must be a positive whole number",
            ));
        }
        Id::new(&derive.value.from)
            .map_err(|e| err(Some(&derive.file), format!("derive.from: {e}")))?;
        return Ok((
            Set::Derived(Derive {
                version,
                name,
                from: derive.value.from,
                time_scale: derive.value.time_scale,
            }),
            Sources::new(),
        ));
    }

    let planet = planet.ok_or_else(|| required("planet"))?;
    let homeworld = homeworld.ok_or_else(|| required("homeworld"))?;
    let scoring = scoring.ok_or_else(|| required("scoring"))?;
    let worldgen = worldgen.ok_or_else(|| required("worldgen"))?;

    // Where each table came from, so a problem found after the merge names its file.
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    for (key, file) in [
        ("planet", &planet.file),
        ("homeworld", &homeworld.file),
        ("scoring", &scoring.file),
        ("worldgen", &worldgen.file),
    ] {
        sources.insert(key.to_owned(), file.clone());
    }
    for (id, s) in &resources {
        sources.insert(format!("resources.{id}"), s.file.clone());
    }
    for (id, s) in &buildings {
        sources.insert(format!("buildings.{id}"), s.file.clone());
    }
    for (id, s) in &ships {
        sources.insert(format!("ships.{id}"), s.file.clone());
    }
    let (planet, scoring) = (planet.value, scoring.value);

    let resources = convert_resources(resources)?;
    let buildings = convert_buildings(buildings)?;
    let ships = convert_ships(ships)?;
    let homeworld = convert_homeworld(homeworld)?;
    let worldgen = convert_worldgen(worldgen)?;

    let catalog = Catalog {
        version,
        name,
        slots: planet.slots,
        planet_score: scoring.planet,
        resources,
        buildings,
        ships,
        homeworld,
        worldgen,
    };
    validate(&catalog).map_err(|e| in_its_file(e, &sources))?;
    Ok((Set::Full(catalog), sources))
}

/// The file of the table a field path is about (`ships.hauler.cost` is about `ships.hauler`),
/// if one is.
#[must_use]
pub fn file_of<'a>(path: &str, sources: &'a Sources) -> Option<&'a String> {
    sources
        .iter()
        .filter(|(key, _)| {
            path == key.as_str()
                || path
                    .strip_prefix(key.as_str())
                    .is_some_and(|rest| rest.starts_with('.'))
        })
        .max_by_key(|(key, _)| key.len())
        .map(|(_, file)| file)
}

/// Names the file of the table a problem is about (`ships.hauler.cost: ...` is about
/// `ships.hauler`), when the problem names one table. A problem spanning entries, such as a
/// resource made from two inputs, keeps no file, and the loader names the set.
fn in_its_file(mut e: CatalogError, sources: &BTreeMap<String, String>) -> CatalogError {
    if e.file.is_none() {
        let path = e.problem.split([':', ' ']).next().unwrap_or("");
        if let Some(file) = file_of(path, sources) {
            e.file = Some(file.clone());
        }
    }
    e
}

fn field<T>(file: &str, path: &str, result: Result<T, String>) -> Result<T, CatalogError> {
    result.map_err(|e| err(Some(file), format!("{path}: {e}")))
}

fn display(
    name: String,
    short: Option<String>,
    plural: Option<String>,
    order: Option<i64>,
    description: Option<String>,
) -> Display {
    Display {
        name,
        short,
        plural,
        order,
        description: description.unwrap_or_default(),
    }
}

fn cost(
    file: &str,
    path: &str,
    cost: BTreeMap<String, String>,
) -> Result<BTreeMap<Id, i64>, CatalogError> {
    let mut out = BTreeMap::new();
    for (id, amount) in cost {
        let key = field(file, path, Id::new(&id))?;
        let grams = field(file, &format!("{path}.{id}"), units::mass(&amount))?;
        out.insert(key, grams);
    }
    Ok(out)
}

fn convert_resources(
    entries: BTreeMap<String, Sourced<ResourceT>>,
) -> Result<BTreeMap<Id, Resource>, CatalogError> {
    let mut out = BTreeMap::new();
    for (id, Sourced { file, value: r }) in entries {
        let p = format!("resources.{id}");
        let key = field(&file, &p, Id::new(&id))?;
        let resource = Resource {
            display: display(r.name, r.short, None, r.order, r.description),
            planet_cap_g: field(
                &file,
                &format!("{p}.planet_cap"),
                units::mass(&r.planet_cap),
            )?,
            score: MassScore {
                points: r.score.points,
                per_g: field(&file, &format!("{p}.score.per"), units::mass(&r.score.per))?,
            },
        };
        out.insert(key, resource);
    }
    Ok(out)
}

fn convert_buildings(
    entries: BTreeMap<String, Sourced<BuildingT>>,
) -> Result<BTreeMap<Id, Building>, CatalogError> {
    let mut out = BTreeMap::new();
    for (id, Sourced { file, value: b }) in entries {
        let p = format!("buildings.{id}");
        let key = field(&file, &p, Id::new(&id))?;
        let roles = [
            b.extractor.is_some(),
            b.converter.is_some(),
            b.shipyard.is_some(),
        ];
        if roles.iter().filter(|r| **r).count() != 1 {
            return Err(err(
                Some(&file),
                format!("{p}: a building has exactly one role: extractor, converter or shipyard"),
            ));
        }
        let role = if let Some(e) = b.extractor {
            let (rate, resource) = field(
                &file,
                &format!("{p}.extractor.extracts"),
                units::rate_of(&e.extracts),
            )?;
            Role::Extractor {
                resource: field(&file, &format!("{p}.extractor.extracts"), Id::new(resource))?,
                rate_g_per_h: rate,
            }
        } else if let Some(c) = b.converter {
            let rp = format!("{p}.converter.recipe");
            let recipe = field(&file, &rp, units::recipe(&c.recipe))?;
            let sp = format!("{p}.converter.speed");
            let (intake, of) = field(&file, &sp, units::rate_of(&c.speed))?;
            if of != recipe.input {
                return Err(err(
                    Some(&file),
                    format!(
                        "{sp}: the speed is measured on the recipe's input, `{}`, not `{of}`",
                        recipe.input
                    ),
                ));
            }
            let input = field(&file, &rp, Id::new(recipe.input))?;
            let output = field(&file, &rp, Id::new(recipe.output))?;
            if input == output {
                return Err(err(
                    Some(&file),
                    format!("{rp}: the input and output must differ"),
                ));
            }
            Role::Converter {
                input,
                a: recipe.a,
                output,
                b: recipe.b,
                intake_g_per_h: intake,
            }
        } else if let Some(s) = b.shipyard {
            Role::Shipyard {
                parallel_builds: s.parallel_builds,
            }
        } else {
            unreachable!("exactly one role was checked above")
        };
        let building = Building {
            display: display(b.name, None, b.plural, b.order, b.description),
            cost: cost(&file, &format!("{p}.cost"), b.cost)?,
            build_time_ms: field(
                &file,
                &format!("{p}.build_time"),
                units::duration(&b.build_time),
            )?,
            demolition_time_ms: field(
                &file,
                &format!("{p}.demolition_time"),
                units::duration(&b.demolition_time),
            )?,
            score: b.score,
            role,
        };
        out.insert(key, building);
    }
    Ok(out)
}

fn convert_ships(
    entries: BTreeMap<String, Sourced<ShipT>>,
) -> Result<BTreeMap<Id, Ship>, CatalogError> {
    let mut out = BTreeMap::new();
    for (id, Sourced { file, value: s }) in entries {
        let p = format!("ships.{id}");
        let key = field(&file, &p, Id::new(&id))?;
        let cargo = match s.cargo_capacity {
            Some(c) => field(&file, &format!("{p}.cargo_capacity"), units::mass(&c))?,
            None => 0,
        };
        let ship = Ship {
            display: display(s.name, None, s.plural, s.order, s.description),
            cost: cost(&file, &format!("{p}.cost"), s.cost)?,
            build_time_ms: field(
                &file,
                &format!("{p}.build_time"),
                units::duration(&s.build_time),
            )?,
            speed_du_per_h: field(&file, &format!("{p}.speed"), units::speed(&s.speed))?,
            cargo_capacity_g: cargo,
            colonizes: s.colonizes.unwrap_or(false),
            score: s.score,
        };
        out.insert(key, ship);
    }
    Ok(out)
}

fn convert_homeworld(h: Sourced<HomeworldT>) -> Result<Homeworld, CatalogError> {
    let file = h.file;
    let mut buildings = BTreeMap::new();
    for (id, count) in h.value.buildings {
        buildings.insert(field(&file, "homeworld.buildings", Id::new(&id))?, count);
    }
    let mut stocks = BTreeMap::new();
    for (id, amount) in h.value.stocks {
        let key = field(&file, "homeworld.stocks", Id::new(&id))?;
        stocks.insert(
            key,
            field(
                &file,
                &format!("homeworld.stocks.{id}"),
                units::mass(&amount),
            )?,
        );
    }
    Ok(Homeworld { buildings, stocks })
}

fn convert_worldgen(w: Sourced<WorldgenT>) -> Result<WorldgenSpec, CatalogError> {
    let file = w.file;
    let w = w.value;
    let d =
        |path: &str, text: &str| field(&file, &format!("worldgen.{path}"), units::distance(text));
    Ok(WorldgenSpec {
        planets_per_expected_player: w.planets_per_expected_player,
        cube_size_du: d("cube_size", &w.cube_size)?,
        min_planet_spacing_du: d("min_planet_spacing", &w.min_planet_spacing)?,
        homeworld_min_spacing_du: d("homeworld_min_spacing", &w.homeworld_min_spacing)?,
        homeworld_neighbor_radius_du: d("homeworld_neighbor_radius", &w.homeworld_neighbor_radius)?,
        homeworld_min_neighbors: w.homeworld_min_neighbors,
    })
}

// --- Validation ---

fn positive(path: &str, value: i64) -> Result<(), CatalogError> {
    if value <= 0 {
        return Err(err(None, format!("{path}: must be positive, not {value}")));
    }
    Ok(())
}

fn not_negative(path: &str, value: i64) -> Result<(), CatalogError> {
    if value < 0 {
        return Err(err(
            None,
            format!("{path}: must not be negative, not {value}"),
        ));
    }
    Ok(())
}

/// A cost: known resources, positive amounts, each an exact rate over the build time (D-022).
fn check_cost(
    path: &str,
    cost: &BTreeMap<Id, i64>,
    build_time_ms: i64,
    resources: &BTreeMap<Id, Resource>,
) -> Result<(), CatalogError> {
    positive(&format!("{path}.build_time"), build_time_ms)?;
    for (id, grams) in cost {
        if !resources.contains_key(id) {
            return Err(err(None, format!("{path}.cost: unknown resource \"{id}\"")));
        }
        positive(&format!("{path}.cost.{id}"), *grams)?;
        let rate = voidforge_core::rules::build_rate_g_per_h(*grams, build_time_ms);
        if rate.is_none() {
            return Err(err(
                None,
                format!(
                    "{path}.cost.{id}: {grams} g over {build_time_ms} ms is not a whole number of grams per hour; adjust the cost or the build time"
                ),
            ));
        }
    }
    Ok(())
}

/// Every structural rule of slice 72's narrowed model (RULING-7, RULING-8). Numeric limits the
/// engine relies on are also checked by `Rules::validate` once the catalog is adapted.
pub fn validate(c: &Catalog) -> Result<(), CatalogError> {
    positive("planet.slots", i64::from(c.slots))?;
    not_negative("scoring.planet", c.planet_score)?;
    for (id, r) in &c.resources {
        let p = format!("resources.{id}");
        if r.display.name.trim().is_empty() {
            return Err(err(None, format!("{p}.name: must not be empty")));
        }
        positive(&format!("{p}.planet_cap"), r.planet_cap_g)?;
        not_negative(&format!("{p}.score.points"), r.score.points)?;
        positive(&format!("{p}.score.per"), r.score.per_g)?;
    }

    // Each resource has one source (RULING-7): all extractors, or all converters from one input.
    let mut extracted: BTreeMap<&Id, Vec<&Id>> = BTreeMap::new();
    let mut made_from: BTreeMap<&Id, BTreeMap<&Id, Vec<&Id>>> = BTreeMap::new();
    let mut shipyards = 0_usize;
    for (id, b) in &c.buildings {
        let p = format!("buildings.{id}");
        if b.display.name.trim().is_empty() {
            return Err(err(None, format!("{p}.name: must not be empty")));
        }
        check_cost(&p, &b.cost, b.build_time_ms, &c.resources)?;
        positive(&format!("{p}.demolition_time"), b.demolition_time_ms)?;
        not_negative(&format!("{p}.score"), b.score)?;
        match &b.role {
            Role::Extractor {
                resource,
                rate_g_per_h,
            } => {
                if !c.resources.contains_key(resource) {
                    return Err(err(
                        None,
                        format!("{p}.extractor.extracts: unknown resource \"{resource}\""),
                    ));
                }
                positive(&format!("{p}.extractor.extracts"), *rate_g_per_h)?;
                extracted.entry(resource).or_default().push(id);
            }
            Role::Converter {
                input,
                a,
                output,
                b: per_batch,
                intake_g_per_h,
            } => {
                for r in [input, output] {
                    if !c.resources.contains_key(r) {
                        return Err(err(
                            None,
                            format!("{p}.converter.recipe: unknown resource \"{r}\""),
                        ));
                    }
                }
                positive(&format!("{p}.converter.speed"), *intake_g_per_h)?;
                if intake_g_per_h.checked_rem(*a) != Some(0) {
                    return Err(err(
                        None,
                        format!(
                            "{p}.converter.speed: {intake_g_per_h} g/h is not a whole number of batches of {a} g of {input}; the intake must be a multiple of the recipe's input amount"
                        ),
                    ));
                }
                if converter_output_g_per_h(*intake_g_per_h, *a, *per_batch).is_none() {
                    return Err(err(
                        None,
                        format!(
                            "{p}.converter.speed: its output rate, {intake_g_per_h} g/h / {a} * {per_batch} g of {output}, is too large (beyond 64 bits)"
                        ),
                    ));
                }
                made_from
                    .entry(output)
                    .or_default()
                    .entry(input)
                    .or_default()
                    .push(id);
            }
            Role::Shipyard { parallel_builds } => {
                positive(
                    &format!("{p}.shipyard.parallel_builds"),
                    i64::from(*parallel_builds),
                )?;
                shipyards = shipyards.saturating_add(1);
            }
        }
    }
    for (output, inputs) in &made_from {
        if let Some(extractors) = extracted.get(output) {
            let makers = inputs.values().flatten();
            return Err(err_across(
                format!(
                    "{output} is both extracted and made by a recipe; a resource has one source (slice 72, RULING-7)"
                ),
                extractors
                    .iter()
                    .chain(makers)
                    .map(|b| format!("buildings.{b}")),
            ));
        }
        if inputs.len() > 1 {
            let named: Vec<String> = inputs
                .iter()
                .map(|(input, by)| {
                    let by: Vec<&str> = by.iter().map(|b| b.as_str()).collect();
                    format!("{input} (by {})", by.join(", "))
                })
                .collect();
            return Err(err_across(
                format!(
                    "{output} is made from {}; recipes into one resource must share an input (slice 72, RULING-7)",
                    named.join(" and ")
                ),
                inputs.values().flatten().map(|b| format!("buildings.{b}")),
            ));
        }
    }
    // The converter graph is cycle-free: follow each resource's single input upwards.
    for start in made_from.keys() {
        let mut seen: Vec<&Id> = vec![start];
        let mut at: &Id = start;
        while let Some(inputs) = made_from.get(at) {
            let Some((input, _)) = inputs.iter().next() else {
                break;
            };
            if seen.contains(input) {
                let path: Vec<&str> = seen.iter().map(|r| r.as_str()).collect();
                // The converters of each step, from the first resource back to `input`.
                let steps = seen
                    .iter()
                    .filter_map(|r| made_from.get(r))
                    .flat_map(|i| i.values().flatten());
                return Err(err_across(
                    format!(
                        "recipes form a cycle through {} and back to {input}",
                        path.join(" <- ")
                    ),
                    steps.map(|b| format!("buildings.{b}")),
                ));
            }
            seen.push(input);
            at = input;
        }
    }

    // A reader tells kinds apart by name, and amounts by short (phase4-ux §10.1): `Drill #2` and
    // `Drill #9` are never two kinds, and `500.0 t of ore` never two resources.
    distinct(
        "resources",
        "name",
        c.resources
            .iter()
            .map(|(id, r)| (id, r.display.name.as_str())),
    )?;
    distinct(
        "resources",
        "short",
        c.resources.iter().map(|(id, r)| {
            (
                id,
                r.display
                    .short
                    .as_deref()
                    .unwrap_or(r.display.name.as_str()),
            )
        }),
    )?;
    distinct(
        "buildings",
        "name",
        c.buildings
            .iter()
            .map(|(id, b)| (id, b.display.name.as_str())),
    )?;
    distinct(
        "ships",
        "name",
        c.ships.iter().map(|(id, s)| (id, s.display.name.as_str())),
    )?;

    let mut colonizers = 0_usize;
    let mut carriers = 0_usize;
    for (id, s) in &c.ships {
        let p = format!("ships.{id}");
        if s.display.name.trim().is_empty() {
            return Err(err(None, format!("{p}.name: must not be empty")));
        }
        check_cost(&p, &s.cost, s.build_time_ms, &c.resources)?;
        positive(&format!("{p}.speed"), s.speed_du_per_h)?;
        not_negative(&format!("{p}.cargo_capacity"), s.cargo_capacity_g)?;
        not_negative(&format!("{p}.score"), s.score)?;
        if s.colonizes {
            if s.cargo_capacity_g != 0 {
                return Err(err(
                    None,
                    format!("{p}.cargo_capacity: a colonizer carries nothing (D-027)"),
                ));
            }
            colonizers = colonizers.saturating_add(1);
        }
        if s.cargo_capacity_g > 0 {
            carriers = carriers.saturating_add(1);
        }
    }
    if shipyards == 0 {
        return Err(err_across(
            "the game needs at least one building with the shipyard role",
            [String::from("buildings")],
        ));
    }
    if colonizers == 0 {
        return Err(err_across(
            "the game needs at least one ship with `colonizes = true`",
            [String::from("ships")],
        ));
    }
    if carriers == 0 {
        return Err(err_across(
            "the game needs at least one ship with a cargo capacity",
            [String::from("ships")],
        ));
    }

    for (id, count) in &c.homeworld.buildings {
        if !c.buildings.contains_key(id) {
            return Err(err(
                None,
                format!("homeworld.buildings: unknown building \"{id}\""),
            ));
        }
        let _ = count;
    }
    for (id, grams) in &c.homeworld.stocks {
        if !c.resources.contains_key(id) {
            return Err(err(
                None,
                format!("homeworld.stocks: unknown resource \"{id}\""),
            ));
        }
        not_negative(&format!("homeworld.stocks.{id}"), *grams)?;
    }
    Ok(())
}

/// Refuses two entries of one category whose `field` reads the same, naming both ids. A `short`
/// left out reads as the name, as the view gives it.
fn distinct<'a>(
    category: &str,
    field: &str,
    entries: impl Iterator<Item = (&'a Id, &'a str)>,
) -> Result<(), CatalogError> {
    let mut seen: BTreeMap<&str, &Id> = BTreeMap::new();
    for (id, text) in entries {
        if let Some(first) = seen.insert(text.trim(), id) {
            return Err(err_across(
                format!(
                    "{category}.{first} and {category}.{id} have the same {field} \"{}\"; a player tells them apart by it (D-092)",
                    text.trim()
                ),
                [format!("{category}.{first}"), format!("{category}.{id}")],
            ));
        }
    }
    Ok(())
}

/// Applies a derivation to its base catalog: rates and speeds times `time_scale`, durations
/// divided by it exactly; masses, counts and points unchanged. The result keeps the derived
/// set's own version and name.
pub fn derive(base: &Catalog, d: &Derive) -> Result<Catalog, CatalogError> {
    let k = d.time_scale;
    let times = |path: &str, v: i64| {
        v.checked_mul(k)
            .ok_or_else(|| err(None, format!("{path}: {v} times {k} is too large")))
    };
    let divide = |path: &str, v: i64| {
        if v.checked_rem(k) != Some(0) {
            return Err(err(
                None,
                format!("{path}: {v} ms does not divide exactly by the time scale {k}"),
            ));
        }
        v.checked_div(k)
            .ok_or_else(|| err(None, format!("{path}: cannot divide by {k}")))
    };
    let mut c = base.clone();
    c.version = d.version;
    c.name = d.name.clone();
    for (id, b) in &mut c.buildings {
        let p = format!("buildings.{id}");
        b.build_time_ms = divide(&format!("{p}.build_time"), b.build_time_ms)?;
        b.demolition_time_ms = divide(&format!("{p}.demolition_time"), b.demolition_time_ms)?;
        match &mut b.role {
            Role::Extractor { rate_g_per_h, .. } => {
                *rate_g_per_h = times(&format!("{p}.extractor.extracts"), *rate_g_per_h)?;
            }
            Role::Converter { intake_g_per_h, .. } => {
                *intake_g_per_h = times(&format!("{p}.converter.speed"), *intake_g_per_h)?;
            }
            Role::Shipyard { .. } => {}
        }
    }
    for (id, s) in &mut c.ships {
        let p = format!("ships.{id}");
        s.build_time_ms = divide(&format!("{p}.build_time"), s.build_time_ms)?;
        s.speed_du_per_h = times(&format!("{p}.speed"), s.speed_du_per_h)?;
    }
    validate(&c)?;
    Ok(c)
}
