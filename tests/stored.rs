//! A rule stored by an earlier version still reads.

use magic_automations::engine::Definition;
use serde_json::{json, Value};

/// Every rule 0.6.0's contract fixtures held, as it serialized them: never
/// regenerated. Each reads as it was written, but that a notice's `title`
/// and `body` read as its content (0.19.0).
#[test]
fn a_rule_stored_by_0_6_0_reads() {
    let text = include_str!("fixtures/definitions-0.6.0.json");
    let stored: Vec<Value> = serde_json::from_str(text).unwrap();
    assert_eq!(stored.len(), 39);
    let mut notices = 0;
    for json in stored {
        let rule = Definition::from_json(json.clone()).unwrap_or_else(|e| panic!("{e}: {json}"));
        let mut expected = json.clone();
        notices += written(&mut expected);
        assert_eq!(serde_json::to_value(rule).unwrap(), expected);
    }
    assert!(notices > 0);
}

/// `value` with every notice of a title and a body as a text of that
/// subject, as 0.19.0 writes it; how many.
fn written(value: &mut Value) -> usize {
    match value {
        Value::Object(map) => {
            let mut found = 0;
            if map.get("do") == Some(&json!("notify")) {
                let title = map.remove("title").unwrap();
                let body = map.remove("body").unwrap();
                map.insert(
                    "content".into(),
                    json!({"text": {"subject": title, "text": body}}),
                );
                found += 1;
            }
            found + map.values_mut().map(written).sum::<usize>()
        }
        Value::Array(items) => items.iter_mut().map(written).sum(),
        _ => 0,
    }
}
