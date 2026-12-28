#[path = "../src/templates.rs"]
mod templates;
use std::collections::BTreeMap;
use templates::*;

fn decode(s: &str) -> String {
    if s == "␀" {
        return String::new();
    }
    s.replace('␍', "\r").replace('␊', "\n")
}

fn names(s: &str) -> Vec<String> {
    s.split(',')
        .filter(|x| !x.is_empty())
        .map(|x| x.to_string())
        .collect()
}

fn variable(name: &str, required: bool, default: Option<&str>) -> Variable {
    Variable {
        name: name.to_string(),
        required,
        default_value: default.map(|d| d.to_string()),
    }
}

#[test]
fn golden_template_cases() {
    let content = include_str!("fixtures/templates.tsv");
    let mut rows = 0;

    for line in content.lines().skip(1) {
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        assert_eq!(cols.len(), 8, "line must have exactly 8 columns");

        let id = cols[0];
        let mode = cols[1];
        let manual = mode == "manual";
        let body = decode(cols[2]);
        let definitions_raw = cols[3];
        let inputs_raw = cols[4];
        let expected_field_names = names(cols[5]);
        let missing_names = names(cols[6]);
        let expected_text = decode(cols[7]);

        // Parse definitions
        let mut variables = Vec::new();
        for entry in definitions_raw.split(';') {
            if entry.is_empty() {
                continue;
            }
            let tokens = entry.splitn(3, '=').collect::<Vec<&str>>();
            assert_eq!(tokens.len(), 3, "definition entry must have 3 tokens");
            let name = tokens[0];
            let required = tokens[1] == "1";
            let default_str = tokens[2];
            let default = if default_str == "~" {
                None
            } else {
                Some(default_str)
            };
            variables.push(variable(name, required, default));
        }

        // Parse inputs
        let mut inputs = BTreeMap::new();
        for entry in inputs_raw.split(';') {
            if entry.is_empty() {
                continue;
            }
            let (name, value) = entry.split_once('=').unwrap();
            inputs.insert(name.to_string(), value.to_string());
        }

        let template = Template {
            body: body.clone(),
            manual,
            variables,
        };

        // Check automatic_body
        if manual {
            assert_eq!(
                template.automatic_body(),
                None,
                "case {}: automatic_body should be None for manual mode",
                id
            );
        } else {
            assert_eq!(
                template.automatic_body(),
                Some(body.as_str()),
                "case {}: automatic_body should be Some(body) for plain mode",
                id
            );
        }

        // Check fields
        let field_names = template
            .fields()
            .into_iter()
            .map(|field| field.name)
            .collect::<Vec<_>>();
        assert_eq!(
            field_names, expected_field_names,
            "case {}: field names mismatch",
            id
        );

        // Check preview
        let preview = template.preview(&inputs);
        assert_eq!(
            preview.text, expected_text,
            "case {}: preview text mismatch",
            id
        );
        assert_eq!(
            preview.missing, missing_names,
            "case {}: preview missing names mismatch",
            id
        );

        // Check finish
        if missing_names.is_empty() {
            let result = preview.finish();
            assert!(result.is_ok(), "case {}: finish should return Ok", id);
            assert_eq!(
                result.unwrap(),
                expected_text,
                "case {}: finish text mismatch",
                id
            );
        } else {
            let result = preview.finish();
            assert!(result.is_err(), "case {}: finish should return Err", id);
            assert_eq!(
                result.unwrap_err(),
                missing_names,
                "case {}: finish err names mismatch",
                id
            );
        }

        rows += 1;
    }

    assert!(
        rows >= 12,
        "at least 12 input rows were exercised, got {}",
        rows
    );
}

#[test]
fn edit_compares_effective_fields_and_exact_body() {
    let first = Template {
        body: "{{z}} {{a}}".into(),
        manual: true,
        variables: vec![variable("z", true, None), variable("a", false, Some("A"))],
    };
    let mut next = first.clone();
    next.variables.reverse();
    next.variables.push(variable("unused", false, None));
    assert!(first.same_definition(&next));
    next.variables[0] = variable("a", false, Some("B"));
    assert!(!first.same_definition(&next));
    next = first.clone();
    next.body += "!";
    assert!(!first.same_definition(&next));
}

#[test]
fn test_template_diff() {
    let old = Template {
        body: "{{z}} {{a}}".to_string(),
        manual: true,
        variables: vec![variable("z", true, None), variable("a", false, Some("A"))],
    };
    let new = Template {
        body: "{{a}} {{b}}".to_string(),
        manual: true,
        variables: vec![variable("a", false, Some("A2")), variable("b", true, None)],
    };
    let d = old.diff(&new);
    assert_eq!(d.old_body, "{{z}} {{a}}");
    assert_eq!(d.new_body, "{{a}} {{b}}");
    assert_eq!(
        d.variable_changes,
        vec![
            VariableChange {
                name: "z".to_string(),
                before: Some(variable("z", true, None)),
                after: None
            },
            VariableChange {
                name: "a".to_string(),
                before: Some(variable("a", false, Some("A"))),
                after: Some(variable("a", false, Some("A2")))
            },
            VariableChange {
                name: "b".to_string(),
                before: None,
                after: Some(variable("b", true, None))
            },
        ]
    );
}
