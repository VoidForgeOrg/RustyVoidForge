//! Every `ErrorCode`'s copy is phase4-ux §6.1's, and the web's own states are §6.2's (P4.2,
//! D-059). The expected strings are `fixtures/copy.json`, extracted from dev-design's document
//! rather than restated by hand, so a swapped or edited sentence fails here.

use std::collections::BTreeMap;

use serde::Deserialize;
use voidforge_api_types::error::ErrorCode;
use voidforge_web::api::{ApiError, Unreachable};
use voidforge_web::messages::{Context, Fill, copy, for_error};

#[derive(Deserialize)]
struct Pair {
    page: String,
    command: String,
}

#[derive(Deserialize)]
struct Doc {
    codes: BTreeMap<String, Pair>,
    without_number: BTreeMap<String, String>,
    web: BTreeMap<String, Pair>,
}

fn doc() -> Doc {
    let path = format!("{}/tests/fixtures/copy.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Rules v0's phrases: §6.1's rows are v0's text, the copy extractor substituting v0's names
/// (phase4-ux §10.3).
fn v0_names() -> Option<std::sync::Arc<voidforge_web::messages::Phrases>> {
    let rules: voidforge_api_types::rules::RulesView =
        serde_json::from_str(include_str!("fixtures/rules_v0.json")).unwrap();
    let catalog = voidforge_web::catalog::Catalog::new(rules);
    Some(std::sync::Arc::new(voidforge_web::messages::Phrases::of(
        &catalog, None,
    )))
}

/// The numbers and v0's names.
fn fill() -> Fill {
    Fill {
        planet: Some(4),
        target: Some(9),
        names: v0_names(),
    }
}

/// v0's names without the numbers.
fn no_numbers() -> Fill {
    Fill {
        names: v0_names(),
        ..Fill::default()
    }
}

fn filled(s: &str) -> String {
    s.replace("{p}", "4").replace("{t}", "9")
}

#[test]
fn every_code_has_its_section_6_1_copy_for_a_page_and_an_order() {
    let doc = doc();
    assert_eq!(
        doc.codes.len(),
        ErrorCode::ALL.len(),
        "the table names every code"
    );
    for code in ErrorCode::ALL {
        let want = &doc.codes[code.as_str()];
        assert_eq!(
            copy(code, Context::Page, &fill()),
            filled(&want.page),
            "{code:?}"
        );
        assert_eq!(
            copy(code, Context::Command, &fill()),
            filled(&want.command),
            "{code:?}"
        );
    }
}

#[test]
fn copy_with_a_number_reads_without_it_when_the_page_has_none() {
    let doc = doc();
    for code in ErrorCode::ALL {
        let page = copy(code, Context::Page, &no_numbers());
        match doc.without_number.get(code.as_str()) {
            Some(want) => assert_eq!(&page, want, "{code:?}"),
            None => assert_eq!(page, doc.codes[code.as_str()].page, "{code:?}"),
        }
        let order = copy(code, Context::Command, &fill());
        assert!(
            !page.contains('§') && !order.contains('§'),
            "{code:?}: a document note would ship"
        );
        assert!(
            !page.contains('{') && !page.contains('#'),
            "{code:?}: {page}"
        );
    }
}

#[test]
fn a_message_shows_the_copy_with_the_code_and_the_web_s_own_states_without_one() {
    let doc = doc();
    for code in ErrorCode::ALL {
        let m = for_error(
            &ApiError::Refused {
                code,
                status: code.status(),
                retry_after: None,
            },
            Context::Page,
            &fill(),
        );
        assert_eq!(m.copy, filled(&doc.codes[code.as_str()].page));
        assert_eq!(m.code, Some(code.as_str()));
    }
    for (state, e) in [
        ("unreachable", ApiError::Unreachable(Unreachable::Connect)),
        ("unreachable", ApiError::Unreachable(Unreachable::Timeout)),
        ("unexpected", ApiError::UnexpectedStatus(302)),
        ("unexpected", ApiError::Undecodable { status: 200 }),
    ] {
        let want = &doc.web[state];
        let page = for_error(&e, Context::Page, &fill());
        let order = for_error(&e, Context::Command, &fill());
        assert_eq!((page.copy.as_str(), page.code), (want.page.as_str(), None));
        assert_eq!(
            (order.copy.as_str(), order.code),
            (want.command.as_str(), None)
        );
    }
}

#[derive(Deserialize)]
struct RegisterCode {
    status: u16,
    copy: String,
}

#[derive(Deserialize)]
struct RegisterDoc {
    codes: BTreeMap<String, RegisterCode>,
    landing: BTreeMap<String, String>,
    web: BTreeMap<String, String>,
    web_status: Vec<u16>,
}

/// P6.4: the register page's copy is phase6-ux §4.2's for each code `/register` sends, at its
/// status, and §4.4's for the web's own states; `fixtures/register_copy.json` is extracted from
/// the document (`extract_register_copy.py`).
#[test]
fn the_register_page_s_copy_is_phase6_ux_section_4() {
    use voidforge_web::api::REGISTER_CODES;
    use voidforge_web::messages::{
        REGISTER_NO_ANSWER, REGISTER_UNEXPECTED, REGISTER_UNREACHABLE, for_register, register_copy,
    };
    let path = format!(
        "{}/tests/fixtures/register_copy.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let doc: RegisterDoc = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let named: Vec<&str> = REGISTER_CODES.iter().map(|c| c.as_str()).collect();
    assert_eq!(
        doc.codes.keys().map(String::as_str).collect::<Vec<_>>(),
        {
            let mut n = named.clone();
            n.sort_unstable();
            n
        },
        "the document's table is the client's"
    );
    for code in ErrorCode::ALL {
        match doc.codes.get(code.as_str()) {
            Some(want) => {
                assert_eq!(register_copy(code), Some(want.copy.as_str()), "{code:?}");
                assert_eq!(code.status(), want.status, "{code:?}");
                let m = for_register(&ApiError::Refused {
                    code,
                    status: want.status,
                    retry_after: None,
                });
                assert_eq!(
                    (m.copy.as_str(), m.code, m.status),
                    (want.copy.as_str(), Some(code.as_str()), want.status)
                );
                assert_eq!(m.keep_invite, code != ErrorCode::InvalidInvite);
            }
            None => assert_eq!(register_copy(code), None, "{code:?}"),
        }
    }
    assert_eq!(doc.web["unreachable"], REGISTER_UNREACHABLE);
    assert_eq!(doc.web["no_answer"], REGISTER_NO_ANSWER);
    assert_eq!(doc.web["unexpected"], REGISTER_UNEXPECTED);
    assert_eq!(doc.web_status, [502, 502]);
    for (e, want) in [
        (
            ApiError::Unreachable(Unreachable::Connect),
            REGISTER_UNREACHABLE,
        ),
        (
            ApiError::Unreachable(Unreachable::Timeout),
            REGISTER_NO_ANSWER,
        ),
        (
            ApiError::Unreachable(Unreachable::Other),
            REGISTER_NO_ANSWER,
        ),
        (ApiError::UnexpectedStatus(418), REGISTER_UNEXPECTED),
        (ApiError::Undecodable { status: 201 }, REGISTER_UNEXPECTED),
    ] {
        let m = for_register(&e);
        assert_eq!(
            (m.copy.as_str(), m.code, m.status, m.keep_invite),
            (want, None, 502, true),
            "{e:?}"
        );
    }
}

/// P6.5: the landing page's paragraphs and `<h2>` are phase6-ux §7's landing rows, extracted into
/// `fixtures/register_copy.json` with the register copy.
#[test]
fn the_landing_page_s_copy_is_phase6_ux_section_7() {
    use voidforge_web::pages::{
        LANDING_AWAY, LANDING_HOW, LANDING_REGISTER, LANDING_START, LANDING_WHAT,
    };
    let path = format!(
        "{}/tests/fixtures/register_copy.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let doc: RegisterDoc = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let want: BTreeMap<&str, &str> = doc
        .landing
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        want,
        BTreeMap::from([
            ("paragraph 1", LANDING_WHAT),
            ("paragraph 2", LANDING_START),
            ("paragraph 3", LANDING_AWAY),
            ("h2", LANDING_HOW),
            ("paragraph 4", LANDING_REGISTER),
        ])
    );
}

/// Without `/rules`, the copy that needs a list of kinds uses §10.3's words.
#[test]
fn without_the_rules_the_kind_lists_are_generic() {
    for (code, want) in [
        (
            ErrorCode::NoColonyShip,
            "Colonizing needs a ship that can colonize in the fleet.",
        ),
        (
            ErrorCode::NoCargoVessel,
            "Transport needs a ship with a hold in the fleet.",
        ),
        (
            ErrorCode::InsufficientCapacity,
            "Those ships can't carry that much. Load less, or add ships with a hold.",
        ),
        (
            ErrorCode::NotAShipyard,
            "That building isn't a building that builds ships.",
        ),
    ] {
        assert_eq!(
            copy(code, Context::Command, &Fill::default()),
            want,
            "{code:?}"
        );
    }
}
