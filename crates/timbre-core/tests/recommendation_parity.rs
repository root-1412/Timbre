use serde::Deserialize;
use timbre_core::catalog::recommend::{Recommender, Verdict};
use timbre_core::catalog::{ModelCatalog, Task};
use timbre_core::hardware::HardwareProfile;

const FIXTURE: &str = include_str!("../../../assets/catalog/recommendation_parity.json");

#[derive(Debug, Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    task: String,
    hardware: HardwareProfile,
    expected: Vec<ExpectedRecommendation>,
}

#[derive(Debug, Deserialize)]
struct ExpectedRecommendation {
    model_id: String,
    verdict: Verdict,
    score: f32,
    reasons: Vec<String>,
    warnings: Vec<String>,
}

#[test]
fn rust_recommendations_match_shared_android_fixture() {
    let fixture: Fixture = serde_json::from_str(FIXTURE).expect("parity fixture should decode");
    let catalog = ModelCatalog::builtin().expect("bundled catalog should parse");

    assert!(!fixture.cases.is_empty(), "fixture should contain cases");

    for case in fixture.cases {
        let task: Task = case
            .task
            .parse()
            .unwrap_or_else(|error| panic!("case `{}` has invalid task: {error}", case.name));
        let actual = Recommender::evaluate(&catalog, &case.hardware, task);
        assert_eq!(
            actual.len(),
            case.expected.len(),
            "case `{}` recommendation count mismatch",
            case.name
        );

        for (index, (actual, expected)) in actual.iter().zip(case.expected.iter()).enumerate() {
            let context = format!("case `{}` index {index}", case.name);
            assert_eq!(actual.model.id, expected.model_id, "{context}: model id");
            assert_eq!(actual.verdict, expected.verdict, "{context}: verdict");
            assert!(
                (actual.score - expected.score).abs() < 0.0001,
                "{context}: score {} != {}",
                actual.score,
                expected.score
            );
            assert_eq!(actual.reasons, expected.reasons, "{context}: reasons");
            assert_eq!(actual.warnings, expected.warnings, "{context}: warnings");
        }
    }
}
