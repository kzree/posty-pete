use super::*;

fn with_security(schemes: serde_json::Value, security: serde_json::Value) -> serde_json::Value {
    let mut spec = v3(json!({"/x": {"get": {}}}));
    spec["components"] = json!({"securitySchemes": schemes});
    spec["security"] = security;
    spec
}

#[test]
fn each_supported_scheme_becomes_collection_auth_with_variables() {
    let cases = [
        (
            json!({"type": "apiKey", "name": "X-API-Key", "in": "header"}),
            Auth::ApiKey {
                key: "X-API-Key".into(),
                value: "{{apiKey}}".into(),
                location: ApiKeyLocation::Header,
            },
            vec!["apiKey"],
        ),
        (
            json!({"type": "apiKey", "name": "key", "in": "query"}),
            Auth::ApiKey {
                key: "key".into(),
                value: "{{apiKey}}".into(),
                location: ApiKeyLocation::Query,
            },
            vec!["apiKey"],
        ),
        (
            json!({"type": "http", "scheme": "Bearer", "bearerFormat": "JWT"}),
            Auth::Bearer {
                token: "{{token}}".into(),
            },
            vec!["token"],
        ),
        (
            json!({"type": "http", "scheme": "basic"}),
            Auth::Basic {
                username: "{{username}}".into(),
                password: "{{password}}".into(),
            },
            vec!["username", "password"],
        ),
    ];
    for (scheme, auth, variables) in cases {
        let result = convert(with_security(json!({"s": scheme}), json!([{"s": []}])));
        assert_eq!(result.collection.auth, auth);
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let keys: Vec<_> = result.collection.variables[1..]
            .iter()
            .map(|row| (row.key.as_str(), row.value.as_str()))
            .collect();
        let expected: Vec<_> = variables.iter().map(|key| (*key, "")).collect();
        assert_eq!(keys, expected);
        assert_eq!(only_request(&result).request.auth, Auth::Inherit);
        let source = result.collection.source.as_ref().unwrap();
        assert_eq!(source.auth_hash, auth_hash(&auth));
    }
}

#[test]
fn swagger_2_basic_auth() {
    let spec = json!({
        "swagger": "2.0", "info": {"title": "T", "version": "1"}, "host": "h",
        "securityDefinitions": {"b": {"type": "basic"}},
        "security": [{"b": []}],
        "paths": {}
    });
    let result = convert(spec);
    assert!(matches!(result.collection.auth, Auth::Basic { .. }));
    assert_eq!(variable(&result, "baseUrl").unwrap(), "https://h");
}

#[test]
fn unsupported_schemes_leave_auth_empty_with_a_warning() {
    let cases = [
        (json!({"type": "oauth2", "flows": {}}), "OAuth 2.0"),
        (
            json!({"type": "openIdConnect", "openIdConnectUrl": "https://x"}),
            "OpenID Connect",
        ),
        (
            json!({"type": "apiKey", "name": "sid", "in": "cookie"}),
            "an API key in a cookie",
        ),
        (
            json!({"type": "http", "scheme": "digest"}),
            "HTTP digest auth",
        ),
    ];
    for (scheme, label) in cases {
        let result = convert(with_security(json!({"s": scheme}), json!([{"s": []}])));
        assert_eq!(result.collection.auth, Auth::None);
        assert_eq!(
            result.warnings,
            [format!(
                "The API uses {label}, which isn't supported; the collection's auth was left empty."
            )]
        );
        assert_eq!(result.collection.variables.len(), 1);
    }
}

#[test]
fn a_supported_alternative_wins_over_an_unsupported_one() {
    let schemes = json!({
        "oauth": {"type": "oauth2", "flows": {}},
        "key": {"type": "apiKey", "name": "k", "in": "header"}
    });
    let result = convert(with_security(
        schemes.clone(),
        json!([{"oauth": []}, {"key": []}]),
    ));
    assert!(matches!(result.collection.auth, Auth::ApiKey { .. }));
    assert!(result.warnings.is_empty());

    let result = convert(with_security(schemes.clone(), json!([{}, {"oauth": []}])));
    assert_eq!(result.collection.auth, Auth::None);
    assert!(result.warnings.is_empty());

    let result = convert(with_security(schemes, json!([{"key": [], "oauth": []}])));
    assert!(matches!(result.collection.auth, Auth::ApiKey { .. }));
    assert_eq!(
        result.warnings,
        ["The API requires several security schemes together; only the first was used."]
    );
}

#[test]
fn operation_security_overrides_the_global_one() {
    let mut spec = with_security(
        json!({
            "key": {"type": "apiKey", "name": "X-Key", "in": "header"},
            "bearer": {"type": "http", "scheme": "bearer"},
            "oauth": {"type": "oauth2", "flows": {}}
        }),
        json!([{"key": []}]),
    );
    spec["paths"] = json!({
        "/inherit": {"get": {}},
        "/same": {"get": {"security": [{"key": []}]}},
        "/public": {"get": {"security": []}},
        "/bearer": {"get": {"security": [{"bearer": []}]}},
        "/oauth1": {"get": {"security": [{"oauth": ["read"]}]}},
        "/oauth2": {"post": {"security": [{"oauth": ["write"]}]}},
        "/both": {"get": {"security": [{"bearer": [], "key": []}]}},
        "/undefined": {"get": {"security": [{"nope": []}]}}
    });
    let result = convert(spec);
    let auths: Vec<_> = requests(&result.collection.items)
        .iter()
        .map(|saved| saved.request.auth.clone())
        .collect();
    let bearer = Auth::Bearer {
        token: "{{token}}".into(),
    };
    assert_eq!(
        auths,
        [
            Auth::Inherit,
            Auth::Inherit,
            Auth::None,
            bearer.clone(),
            Auth::Inherit,
            Auth::Inherit,
            bearer,
            Auth::None,
        ]
    );
    let keys: Vec<_> = result
        .collection
        .variables
        .iter()
        .map(|row| row.key.as_str())
        .collect();
    assert_eq!(keys, ["baseUrl", "apiKey", "token"]);
    assert_eq!(
        result.warnings,
        [
            "The security scheme \"nope\" isn't defined.",
            "2 operations use OAuth 2.0, which isn't supported; their auth was left empty.",
            "1 operation requires several security schemes together; only its first was used.",
        ]
    );
}
