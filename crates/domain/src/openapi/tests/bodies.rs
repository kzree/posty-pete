use super::*;

#[test]
fn body_examples_win_over_generated_ones() {
    let mut spec = v3(json!({
        "/example": {"post": {"requestBody": {"content": {"application/json": {
            "example": {"b": 2, "a": 1},
            "schema": {"type": "object", "properties": {"z": {"type": "string"}}}
        }}}}},
        "/examples": {"post": {"requestBody": {"content": {"application/json": {
            "examples": {"first": {"$ref": "#/components/examples/One"}, "second": {"value": 2}},
            "schema": {"type": "object"}
        }}}}},
        "/schema-example": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "object", "example": {"from": "schema"}}
        }}}}},
        "/string-example": {"post": {"requestBody": {"content": {"application/json": {
            "example": "{\"compact\":true}"
        }}}}},
        "/generated": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"allOf": [
                {"type": "object", "properties": {"id": {"type": "string", "format": "uuid"}}},
                {"type": "object", "properties": {"at": {"type": "string", "format": "date-time"},
                                                  "ok": {"type": "boolean"},
                                                  "kind": {"oneOf": [{"type": "integer"}, {"type": "string"}]},
                                                  "maybe": {"type": ["null", "string"]}}}
            ]}
        }}}}}
    }));
    spec["components"] = json!({"examples": {"One": {"value": {"one": 1}}}});
    let result = convert(spec);
    let texts: Vec<_> = requests(&result.collection.items)
        .into_iter()
        .map(raw_text)
        .map(str::to_string)
        .collect();
    assert_eq!(texts[0], "{\n  \"b\": 2,\n  \"a\": 1\n}");
    assert_eq!(texts[1], "{\n  \"one\": 1\n}");
    assert_eq!(texts[2], "{\n  \"from\": \"schema\"\n}");
    assert_eq!(texts[3], "{\n  \"compact\": true\n}");
    assert_eq!(
        texts[4],
        "{\n  \"id\": \"00000000-0000-0000-0000-000000000000\",\n  \"at\": \"2024-01-01T00:00:00Z\",\n  \"ok\": true,\n  \"kind\": 0,\n  \"maybe\": \"string\"\n}"
    );
}

#[test]
fn body_media_types_pick_json_then_forms_then_raw() {
    let result = convert(v3(json!({
        "/both": {"post": {"requestBody": {"content": {
            "application/xml": {"example": "<a/>"},
            "application/json": {"example": {"a": 1}}
        }}}},
        "/form": {"post": {"requestBody": {"content": {
            "text/plain": {},
            "application/x-www-form-urlencoded": {"schema": {
                "type": "object", "required": ["name"],
                "properties": {"name": {"type": "string", "example": "Rex"}, "age": {"type": "integer"}}
            }}
        }}}},
        "/multipart": {"post": {"requestBody": {"content": {
            "multipart/form-data": {"schema": {"type": "object", "properties": {
                "note": {"type": "string", "default": "hi"},
                "file": {"type": "string", "format": "binary"},
                "files": {"type": "array", "items": {"type": "string", "format": "binary"}}
            }}}
        }}}},
        "/xml": {"put": {"requestBody": {"content": {"text/xml": {"example": "<pet/>"}}}}},
        "/text": {"put": {"requestBody": {"content": {"text/plain": {"example": "hello"}}}}},
        "/vendor": {"patch": {"requestBody": {"content": {
            "application/merge-patch+json": {"example": {"a": null}}
        }}}},
        "/binary": {"put": {"requestBody": {"content": {"application/octet-stream": {}}}}}
    })));
    let all = requests(&result.collection.items);
    assert_eq!(
        all[0].request.body,
        Body::Raw {
            kind: RawKind::Json,
            text: "{\n  \"a\": 1\n}".into()
        }
    );
    assert_eq!(
        all[1].request.body,
        Body::UrlEncoded(vec![row(true, "name", "Rex"), row(false, "age", "")])
    );
    assert_eq!(
        all[2].request.body,
        Body::FormData(vec![
            row(false, "note", "hi"),
            row(false, "file", ""),
            row(false, "files", "")
        ])
    );
    assert_eq!(
        all[3].request.body,
        Body::Raw {
            kind: RawKind::Xml,
            text: "<pet/>".into()
        }
    );
    assert_eq!(
        all[3].request.headers,
        [row(true, "Content-Type", "text/xml")]
    );
    assert_eq!(
        all[4].request.body,
        Body::Raw {
            kind: RawKind::Text,
            text: "hello".into()
        }
    );
    assert!(all[4].request.headers.is_empty());
    assert_eq!(
        all[5].request.headers,
        [row(true, "Content-Type", "application/merge-patch+json")]
    );
    assert_eq!(all[6].request.body, Body::None);
    assert_eq!(
        result.warnings,
        [
            "2 file fields became empty text fields.",
            "1 request body of type application/octet-stream was left empty."
        ]
    );
}

#[test]
fn huge_generated_examples_are_cut_short() {
    let properties: serde_json::Map<String, serde_json::Value> = (0..5000)
        .map(|i| (format!("field{i}"), json!({"type": "integer"})))
        .collect();
    let deep = (0..20).fold(
        json!({"type": "string"}),
        |inner, _| json!({"type": "object", "properties": {"next": inner}}),
    );
    let result = convert(v3(json!({
        "/wide": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "object", "properties": properties}}}}}},
        "/deep": {"post": {"requestBody": {"content": {"application/json": {"schema": deep}}}}}
    })));
    let all = requests(&result.collection.items);
    let wide: serde_json::Value = serde_json::from_str(raw_text(all[0])).unwrap();
    assert_eq!(wide.as_object().unwrap().len(), example::MAX_NODES - 1);
    let deep: serde_json::Value = serde_json::from_str(raw_text(all[1])).unwrap();
    let mut depth = 0;
    let mut current = &deep;
    while let Some(next) = current.get("next") {
        depth += 1;
        current = next;
    }
    assert_eq!(depth, example::MAX_DEPTH - 1);
    assert_eq!(
        result.warnings,
        ["2 generated example bodies were cut short."]
    );
}

#[test]
fn shared_large_examples_stay_within_the_byte_limit() {
    let big = "x".repeat(64 * 1024);
    let properties: serde_json::Map<String, serde_json::Value> = (0..40)
        .map(|i| {
            (
                format!("field{i}"),
                json!({"$ref": "#/components/schemas/Big"}),
            )
        })
        .collect();
    let mut spec = v3(json!({
        "/schema": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "object", "properties": properties}}}}}},
        "/small": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"$ref": "#/components/schemas/Big"}}}}}},
        "/media": {"post": {"requestBody": {"content": {"application/json": {
            "examples": {"big": {"$ref": "#/components/examples/Big"}}}}}}},
        "/text": {"put": {"requestBody": {"content": {"text/plain": {
            "examples": {"big": {"$ref": "#/components/examples/Text"}}}}}}}
    }));
    spec["components"] = json!({
        "schemas": {"Big": {"type": "string", "example": big}},
        "examples": {
            "Big": {"value": vec![big.clone(); 40]},
            "Text": {"value": "y".repeat(2 * 1024 * 1024)}
        }
    });
    let result = convert(spec);
    let all = requests(&result.collection.items);

    let fields: serde_json::Value = serde_json::from_str(raw_text(all[0])).unwrap();
    let fields = fields.as_object().unwrap();
    assert!(raw_text(all[0]).len() <= example::MAX_BODY_BYTES);
    assert!((1..40).contains(&fields.len()));
    assert!(fields.values().all(|value| value == &json!(big)));

    assert_eq!(raw_text(all[1]), serde_json::to_string(&big).unwrap());

    let items: serde_json::Value = serde_json::from_str(raw_text(all[2])).unwrap();
    assert!(raw_text(all[2]).len() <= example::MAX_BODY_BYTES);
    assert!((1..40).contains(&items.as_array().unwrap().len()));

    assert_eq!(raw_text(all[3]).len(), example::MAX_BODY_BYTES);
    assert_eq!(
        result.warnings,
        ["3 operations had example values cut short (over 1 MB)."]
    );
}

#[test]
fn form_fields_and_parameters_share_a_byte_limit() {
    let big = "x".repeat(64 * 1024);
    let reference = json!({"$ref": "#/components/schemas/Big"});
    let properties: serde_json::Map<String, serde_json::Value> = (0..40)
        .map(|i| (format!("field{i}"), reference.clone()))
        .collect();
    let params: Vec<_> = (0..40)
        .map(|i| json!({"name": format!("q{i}"), "in": "query", "schema": reference}))
        .collect();
    let mut spec = v3(json!({
        "/form": {"post": {"requestBody": {"content": {"application/x-www-form-urlencoded": {
            "schema": {"type": "object", "properties": properties}}}}}},
        "/query": {"get": {"parameters": params}},
        "/small": {"get": {"parameters": [{"name": "q", "in": "query", "schema": reference}]}}
    }));
    spec["components"] = json!({"schemas": {"Big": {"type": "string", "example": big}}});
    let result = convert(spec);
    let all = requests(&result.collection.items);

    let Body::UrlEncoded(fields) = &all[0].request.body else {
        panic!("expected a form body");
    };
    let filled = |rows: &[KeyValue]| {
        let total: usize = rows.iter().map(|row| row.value.len()).sum();
        assert!(total <= example::MAX_BODY_BYTES);
        assert!(
            rows.iter()
                .all(|row| row.value.is_empty() || row.value == big)
        );
        rows.iter().filter(|row| !row.value.is_empty()).count()
    };
    assert_eq!(fields.len(), 40);
    assert!((1..40).contains(&filled(fields)));
    assert_eq!(all[1].request.params.len(), 40);
    assert!((1..40).contains(&filled(&all[1].request.params)));
    assert_eq!(all[2].request.params, [row(false, "q", &big)]);
    assert_eq!(
        result.warnings,
        ["2 operations had example values cut short (over 1 MB)."]
    );
}

#[test]
fn large_enum_and_default_values_are_charged() {
    let big = "x".repeat(64 * 1024);
    let object: serde_json::Map<String, serde_json::Value> =
        (0..40).map(|i| (format!("key{i}"), json!(big))).collect();
    let result = convert(v3(json!({
        "/default": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "object", "default": object}}}}}},
        "/enum": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "array", "enum": [vec![big.clone(); 40]]}}}}}},
        "/huge-string": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "object", "properties": {
                "small": {"type": "integer"},
                "huge": {"type": "string", "enum": ["z".repeat(2 * 1024 * 1024)]}
            }}}}}}}
    })));
    let all = requests(&result.collection.items);
    for saved in &all {
        assert!(raw_text(saved).len() <= example::MAX_BODY_BYTES);
    }
    let default: serde_json::Value = serde_json::from_str(raw_text(all[0])).unwrap();
    assert!((1..40).contains(&default.as_object().unwrap().len()));
    let enumerated: serde_json::Value = serde_json::from_str(raw_text(all[1])).unwrap();
    assert!((1..40).contains(&enumerated.as_array().unwrap().len()));
    assert_eq!(raw_text(all[2]), "{\n  \"small\": 0\n}");
    assert_eq!(
        result.warnings,
        ["3 operations had example values cut short (over 1 MB)."]
    );
}

#[test]
fn cut_short_examples_convert_the_same_every_time() {
    let big = "x".repeat(64 * 1024);
    let properties: serde_json::Map<String, serde_json::Value> = (0..40)
        .map(|i| {
            (
                format!("field{i}"),
                json!({"$ref": "#/components/schemas/Big"}),
            )
        })
        .collect();
    let mut spec = v3(json!({
        "/a": {"post": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "object", "properties": properties}}}}}},
        "/b": {"put": {"requestBody": {"content": {"application/json": {
            "schema": {"type": "array", "items": {"$ref": "#/components/schemas/Big"},
                       "default": vec![big.clone(); 40]}}}}}}
    }));
    spec["components"] = json!({"schemas": {"Big": {"type": "string", "example": big}}});
    let first = convert(spec.clone());
    let second = convert(spec);
    let snapshot = |result: &ImportResult| {
        requests(&result.collection.items)
            .into_iter()
            .map(|saved| (saved.request.clone(), saved.origin.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(snapshot(&first), snapshot(&second));
    assert_eq!(first.warnings, second.warnings);
}
