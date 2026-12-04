//! A rule stored by an earlier version still reads.

use magic_automations::engine::Definition;

/// Every rule 0.6.0's contract fixtures held, as it serialized them: never
/// regenerated.
#[test]
fn a_rule_stored_by_0_6_0_reads() {
    let text = include_str!("fixtures/definitions-0.6.0.json");
    let stored: Vec<serde_json::Value> = serde_json::from_str(text).unwrap();
    assert_eq!(stored.len(), 39);
    for json in stored {
        let rule = Definition::from_json(json.clone()).unwrap_or_else(|e| panic!("{e}: {json}"));
        assert_eq!(serde_json::to_value(rule).unwrap(), json);
    }
}
