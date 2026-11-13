use super::*;

#[test]
fn params_merge_path_and_operation_levels() {
    let result = convert(v3(json!({
        "/users/{userId}/posts/{postId}": {
            "parameters": [
                {"name": "userId", "in": "path", "required": true, "schema": {"type": "string", "default": "u1"}},
                {"name": "page", "in": "query", "schema": {"type": "integer", "default": 1}},
                {"name": "X-Shared", "in": "header", "required": true, "schema": {"type": "string"}}
            ],
            "get": {
                "parameters": [
                    {"name": "page", "in": "query", "required": true, "example": 3},
                    {"name": "sort", "in": "query", "schema": {"type": "string", "enum": ["asc", "desc"]}},
                    {"name": "ids", "in": "query", "example": [1, 2]},
                    {"name": "postId", "in": "path", "required": true,
                     "examples": {"one": {"value": "p9"}}},
                    {"name": "Accept", "in": "header", "schema": {"type": "string"}},
                    {"name": "X-Request-Id", "in": "header", "schema": {"type": "string", "example": "abc"}},
                    {"name": "session", "in": "cookie", "schema": {"type": "string"}}
                ]
            }
        }
    })));
    let saved = only_request(&result);
    assert_eq!(
        saved.request.url,
        "{{baseUrl}}/users/{{userId}}/posts/{{postId}}"
    );
    assert_eq!(
        saved.request.params,
        [
            row(true, "page", "3"),
            row(false, "sort", "asc"),
            row(false, "ids", "1,2")
        ]
    );
    assert_eq!(
        saved.request.headers,
        [row(true, "X-Shared", ""), row(false, "X-Request-Id", "abc")]
    );
    assert_eq!(variable(&result, "userId").unwrap(), "u1");
    assert_eq!(variable(&result, "postId").unwrap(), "p9");
    assert_eq!(result.warnings, ["1 cookie parameter was skipped."]);
}

#[test]
fn path_variables_are_added_once_and_filled_by_a_later_example() {
    let result = convert(v3(json!({
        "/a/{id}": {"get": {}},
        "/b/{id}/{id2}": {"get": {"parameters": [
            {"name": "id", "in": "path", "required": true, "example": 5}
        ]}},
        "/c/{id}": {"get": {"parameters": [
            {"name": "id", "in": "path", "required": true, "example": 6}
        ]}}
    })));
    let keys: Vec<_> = result
        .collection
        .variables
        .iter()
        .map(|row| (row.key.as_str(), row.value.as_str()))
        .collect();
    assert_eq!(
        keys,
        [
            ("baseUrl", "https://api.example.com/v1"),
            ("id", "5"),
            ("id2", "")
        ]
    );
}
