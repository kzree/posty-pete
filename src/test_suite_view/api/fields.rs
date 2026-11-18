//! The typed fields of checks and extractions: their text, parsing and
//! validation.

use std::mem::discriminant;

use domain::{
    response::StatusClass,
    test_suite::{
        Check, ExtractSource, Extraction, JsonType, json_path_problem, json_value_text,
        parse_json_value,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum Field {
    Status,
    Min,
    Max,
    Ms,
    HeaderName,
    HeaderValue,
    Text,
    Path,
    JsonValue,
    Length,
    Variable,
}

impl Field {
    pub(in crate::test_suite_view) fn label(self) -> &'static str {
        match self {
            Self::Status => "Status",
            Self::Min => "From",
            Self::Max => "To",
            Self::Ms => "Milliseconds",
            Self::HeaderName => "Header",
            Self::HeaderValue | Self::JsonValue => "Value",
            Self::Text => "Text",
            Self::Path => "JSON path",
            Self::Length => "Length",
            Self::Variable => "Variable",
        }
    }

    pub(in crate::test_suite_view) fn placeholder(self) -> &'static str {
        match self {
            Self::Status | Self::Min => "200",
            Self::Max => "299",
            Self::Ms => "1000",
            Self::HeaderName => "Content-Type",
            Self::HeaderValue => "application/json",
            Self::Text => "Text to look for",
            Self::Path => "$.data.id",
            Self::JsonValue => "JSON, or plain text",
            Self::Length => "0",
            Self::Variable => "token",
        }
    }

    /// What's wrong with `text` in this field, if anything. Empty text
    /// fields aren't flagged; their placeholder shows what goes there.
    pub(in crate::test_suite_view) fn problem(self, text: &str) -> Option<String> {
        let text = text.trim();
        match self {
            Self::Status | Self::Min | Self::Max => {
                parse_status(text).is_none().then(|| STATUS_PROBLEM.into())
            }
            Self::Ms => text
                .parse::<u64>()
                .is_err()
                .then(|| "Enter a whole number of milliseconds.".into()),
            Self::Length => text
                .parse::<usize>()
                .is_err()
                .then(|| "Enter a whole number.".into()),
            Self::Path if !text.is_empty() => json_path_problem(text),
            _ => None,
        }
    }
}

const STATUS_PROBLEM: &str = "Enter a status code from 100 to 999.";

fn parse_status(text: &str) -> Option<u16> {
    text.trim()
        .parse()
        .ok()
        .filter(|status| (100..=999).contains(status))
}

/// A kind of check the editor can add, with the check it starts as.
pub(in crate::test_suite_view) struct CheckKind {
    pub(in crate::test_suite_view) group: &'static str,
    pub(in crate::test_suite_view) name: &'static str,
    pub(in crate::test_suite_view) check: fn() -> Check,
}

pub(in crate::test_suite_view) const CHECK_KINDS: &[CheckKind] = &[
    CheckKind {
        group: "Status",
        name: "Status code",
        check: || Check::StatusEquals { status: 200 },
    },
    CheckKind {
        group: "Status",
        name: "Status class",
        check: || Check::StatusClass {
            class: StatusClass::Success,
        },
    },
    CheckKind {
        group: "Status",
        name: "Status range",
        check: || Check::StatusInRange { min: 200, max: 299 },
    },
    CheckKind {
        group: "Time",
        name: "Response time",
        check: || Check::TimeBelow { ms: 1000 },
    },
    CheckKind {
        group: "Headers",
        name: "Header exists",
        check: || Check::HeaderExists {
            name: String::new(),
        },
    },
    CheckKind {
        group: "Headers",
        name: "Header equals",
        check: || Check::HeaderEquals {
            name: String::new(),
            value: String::new(),
        },
    },
    CheckKind {
        group: "Headers",
        name: "Header contains",
        check: || Check::HeaderContains {
            name: String::new(),
            value: String::new(),
        },
    },
    CheckKind {
        group: "Body",
        name: "Body contains",
        check: || Check::BodyContains {
            text: String::new(),
        },
    },
    CheckKind {
        group: "Body",
        name: "Body doesn’t contain",
        check: || Check::BodyNotContains {
            text: String::new(),
        },
    },
    CheckKind {
        group: "JSON",
        name: "JSON path exists",
        check: || Check::JsonExists {
            path: String::new(),
        },
    },
    CheckKind {
        group: "JSON",
        name: "JSON path doesn’t exist",
        check: || Check::JsonNotExists {
            path: String::new(),
        },
    },
    CheckKind {
        group: "JSON",
        name: "JSON value equals",
        check: || Check::JsonEquals {
            path: String::new(),
            value: "".into(),
        },
    },
    CheckKind {
        group: "JSON",
        name: "JSON value contains",
        check: || Check::JsonContains {
            path: String::new(),
            value: "".into(),
        },
    },
    CheckKind {
        group: "JSON",
        name: "JSON value type",
        check: || Check::JsonType {
            path: String::new(),
            value_type: JsonType::String,
        },
    },
    CheckKind {
        group: "JSON",
        name: "JSON value length",
        check: || Check::JsonLength {
            path: String::new(),
            length: 0,
        },
    },
];

pub(in crate::test_suite_view) const STATUS_CLASSES: [(StatusClass, &str); 5] = [
    (StatusClass::Informational, "1xx"),
    (StatusClass::Success, "2xx"),
    (StatusClass::Redirect, "3xx"),
    (StatusClass::ClientError, "4xx"),
    (StatusClass::ServerError, "5xx"),
];

pub(in crate::test_suite_view) const JSON_TYPES: [(JsonType, &str); 6] = [
    (JsonType::String, "String"),
    (JsonType::Number, "Number"),
    (JsonType::Boolean, "Boolean"),
    (JsonType::Array, "Array"),
    (JsonType::Object, "Object"),
    (JsonType::Null, "Null"),
];

pub(in crate::test_suite_view) fn status_class_name(class: StatusClass) -> &'static str {
    STATUS_CLASSES
        .iter()
        .find(|(c, _)| *c == class)
        .map_or("", |(_, name)| name)
}

pub(in crate::test_suite_view) fn json_type_name(value_type: JsonType) -> &'static str {
    JSON_TYPES
        .iter()
        .find(|(t, _)| *t == value_type)
        .map_or("", |(_, name)| name)
}

/// The check's typed fields and their text, in order. Choices (status
/// class, JSON type) aren't typed and aren't listed.
pub(in crate::test_suite_view) fn check_fields(check: &Check) -> Vec<(Field, String)> {
    match check {
        Check::StatusEquals { status } => vec![(Field::Status, status.to_string())],
        Check::StatusClass { .. } | Check::Unknown(_) => Vec::new(),
        Check::StatusInRange { min, max } => {
            vec![(Field::Min, min.to_string()), (Field::Max, max.to_string())]
        }
        Check::TimeBelow { ms } => vec![(Field::Ms, ms.to_string())],
        Check::HeaderExists { name } => vec![(Field::HeaderName, name.clone())],
        Check::HeaderEquals { name, value } | Check::HeaderContains { name, value } => vec![
            (Field::HeaderName, name.clone()),
            (Field::HeaderValue, value.clone()),
        ],
        Check::BodyContains { text } | Check::BodyNotContains { text } => {
            vec![(Field::Text, text.clone())]
        }
        Check::JsonExists { path }
        | Check::JsonNotExists { path }
        | Check::JsonType { path, .. } => {
            vec![(Field::Path, path.clone())]
        }
        Check::JsonEquals { path, value } | Check::JsonContains { path, value } => vec![
            (Field::Path, path.clone()),
            (Field::JsonValue, json_value_text(value)),
        ],
        Check::JsonLength { path, length } => vec![
            (Field::Path, path.clone()),
            (Field::Length, length.to_string()),
        ],
    }
}

/// `check` with `field` set from `text`; `None` if the text isn't a valid
/// value for it (a number field that doesn't parse) or the check has no
/// such field.
pub(in crate::test_suite_view) fn with_check_field(
    check: &Check,
    field: Field,
    text: &str,
) -> Option<Check> {
    let mut check = check.clone();
    let text_value = || text.to_string();
    match (&mut check, field) {
        (Check::StatusEquals { status }, Field::Status) => *status = parse_status(text)?,
        (Check::StatusInRange { min, .. }, Field::Min) => *min = parse_status(text)?,
        (Check::StatusInRange { max, .. }, Field::Max) => *max = parse_status(text)?,
        (Check::TimeBelow { ms }, Field::Ms) => *ms = text.trim().parse().ok()?,
        (
            Check::HeaderExists { name }
            | Check::HeaderEquals { name, .. }
            | Check::HeaderContains { name, .. },
            Field::HeaderName,
        ) => *name = text_value(),
        (
            Check::HeaderEquals { value, .. } | Check::HeaderContains { value, .. },
            Field::HeaderValue,
        ) => *value = text_value(),
        (Check::BodyContains { text: t } | Check::BodyNotContains { text: t }, Field::Text) => {
            *t = text_value()
        }
        (
            Check::JsonExists { path }
            | Check::JsonNotExists { path }
            | Check::JsonEquals { path, .. }
            | Check::JsonContains { path, .. }
            | Check::JsonType { path, .. }
            | Check::JsonLength { path, .. },
            Field::Path,
        ) => *path = text_value(),
        (Check::JsonEquals { value, .. } | Check::JsonContains { value, .. }, Field::JsonValue) => {
            *value = parse_json_value(text)
        }
        (Check::JsonLength { length, .. }, Field::Length) => *length = text.trim().parse().ok()?,
        _ => return None,
    }
    Some(check)
}

/// A problem with the check as a whole, rather than one of its fields.
pub(in crate::test_suite_view) fn check_problem(check: &Check) -> Option<&'static str> {
    match check {
        Check::StatusInRange { min, max } if min > max => {
            Some("The range starts above where it ends.")
        }
        Check::Unknown(_) => {
            Some("This check isn’t supported in this version, so it always fails.")
        }
        _ => None,
    }
}

/// Where an extraction can take its value from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum SourceKind {
    JsonPath,
    Header,
    Status,
}

pub(in crate::test_suite_view) const SOURCE_KINDS: [SourceKind; 3] =
    [SourceKind::JsonPath, SourceKind::Header, SourceKind::Status];

impl SourceKind {
    pub(in crate::test_suite_view) fn of(source: &ExtractSource) -> Option<Self> {
        match source {
            ExtractSource::JsonPath { .. } => Some(Self::JsonPath),
            ExtractSource::Header { .. } => Some(Self::Header),
            ExtractSource::Status => Some(Self::Status),
            ExtractSource::Unknown(_) => None,
        }
    }

    pub(in crate::test_suite_view) fn name(self) -> &'static str {
        match self {
            Self::JsonPath => "JSON path",
            Self::Header => "Header",
            Self::Status => "Status",
        }
    }

    pub(in crate::test_suite_view) fn source(self) -> ExtractSource {
        match self {
            Self::JsonPath => ExtractSource::default(),
            Self::Header => ExtractSource::Header {
                name: String::new(),
            },
            Self::Status => ExtractSource::Status,
        }
    }
}

/// The extraction's typed fields and their text; none for an unknown source.
pub(in crate::test_suite_view) fn extraction_fields(
    extraction: &Extraction,
) -> Vec<(Field, String)> {
    let source = match &extraction.source {
        ExtractSource::JsonPath { path } => Some((Field::Path, path.clone())),
        ExtractSource::Header { name } => Some((Field::HeaderName, name.clone())),
        ExtractSource::Status => None,
        ExtractSource::Unknown(_) => return Vec::new(),
    };
    std::iter::once((Field::Variable, extraction.name.clone()))
        .chain(source)
        .collect()
}

pub(in crate::test_suite_view) fn with_extraction_field(
    extraction: &Extraction,
    field: Field,
    text: &str,
) -> Option<Extraction> {
    let mut extraction = extraction.clone();
    match (&mut extraction.source, field) {
        (ExtractSource::Unknown(_), _) => return None,
        (_, Field::Variable) => extraction.name = text.to_string(),
        (ExtractSource::JsonPath { path }, Field::Path) => *path = text.to_string(),
        (ExtractSource::Header { name }, Field::HeaderName) => *name = text.to_string(),
        _ => return None,
    }
    Some(extraction)
}

/// What's wrong with the variable name of `extractions[index]`: not a valid
/// name, or one an earlier extraction of the step already sets.
pub(in crate::test_suite_view) fn variable_problem(
    extractions: &[Extraction],
    index: usize,
) -> Option<String> {
    let extraction = extractions.get(index)?;
    if extraction.name.trim().is_empty() {
        return None;
    }
    let Some(name) = extraction.variable_name() else {
        return Some("Variable names can’t contain braces or line breaks.".into());
    };
    extractions[..index]
        .iter()
        .any(|e| e.variable_name() == Some(name))
        .then(|| format!("An earlier extraction already sets {name}."))
}

/// Whether two values have the same fields to edit, so one's inputs can
/// show the other.
pub(in crate::test_suite_view) fn same_check_shape(a: &Check, b: &Check) -> bool {
    discriminant(a) == discriminant(b)
}

pub(in crate::test_suite_view) fn same_extraction_shape(a: &Extraction, b: &Extraction) -> bool {
    discriminant(&a.source) == discriminant(&b.source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_check_kind_round_trips_its_fields() {
        for kind in CHECK_KINDS {
            let check = (kind.check)();
            for (field, text) in check_fields(&check) {
                assert_eq!(
                    with_check_field(&check, field, &text).as_ref(),
                    Some(&check),
                    "{} {field:?}",
                    kind.name
                );
            }
        }
    }

    #[test]
    fn number_fields_reject_what_doesnt_parse() {
        let range = Check::StatusInRange { min: 200, max: 299 };
        assert_eq!(
            with_check_field(&range, Field::Max, " 204 "),
            Some(Check::StatusInRange { min: 200, max: 204 })
        );
        assert_eq!(with_check_field(&range, Field::Min, "abc"), None);
        assert_eq!(with_check_field(&range, Field::Min, "42"), None);
        assert_eq!(with_check_field(&range, Field::Path, "$"), None);
        let time = Check::TimeBelow { ms: 1 };
        assert_eq!(with_check_field(&time, Field::Ms, "-5"), None);
        assert_eq!(
            Field::Status.problem("99").as_deref(),
            Some("Enter a status code from 100 to 999.")
        );
        assert_eq!(Field::Status.problem(" 404 "), None);
        assert!(Field::Ms.problem("").is_some());
        assert!(Field::Length.problem("1.5").is_some());
    }

    #[test]
    fn invalid_json_paths_are_flagged_but_kept() {
        let exists = Check::JsonExists { path: "$".into() };
        assert_eq!(
            with_check_field(&exists, Field::Path, "$.a["),
            Some(Check::JsonExists {
                path: "$.a[".into()
            })
        );
        assert!(Field::Path.problem("$.a[").is_some());
        assert_eq!(Field::Path.problem("$.a[0]"), None);
        assert_eq!(Field::Path.problem("  "), None);
    }

    #[test]
    fn range_and_unknown_checks_have_row_problems() {
        assert!(check_problem(&Check::StatusInRange { min: 300, max: 200 }).is_some());
        assert!(check_problem(&Check::StatusInRange { min: 200, max: 200 }).is_none());
        assert!(check_problem(&Check::unknown("schema")).is_some());
    }

    #[test]
    fn extraction_fields_follow_the_source() {
        let mut extraction = Extraction::new("token", ExtractSource::default());
        assert_eq!(
            extraction_fields(&extraction),
            [
                (Field::Variable, "token".into()),
                (Field::Path, String::new())
            ]
        );
        extraction = with_extraction_field(&extraction, Field::Path, "$.token").unwrap();
        assert_eq!(
            extraction.source,
            ExtractSource::JsonPath {
                path: "$.token".into()
            }
        );
        assert_eq!(
            with_extraction_field(&extraction, Field::HeaderName, "X"),
            None
        );
        let status = Extraction::new("code", ExtractSource::Status);
        assert_eq!(
            extraction_fields(&status),
            [(Field::Variable, "code".into())]
        );
        let unknown = Extraction::new("x", ExtractSource::unknown("cookie"));
        assert!(extraction_fields(&unknown).is_empty());
        assert_eq!(with_extraction_field(&unknown, Field::Variable, "y"), None);
    }

    #[test]
    fn invalid_and_duplicate_variable_names_are_flagged() {
        let named = |name: &str| Extraction::new(name, ExtractSource::Status);
        let extractions = [
            named("token"),
            named(" token "),
            named("{bad}"),
            named(""),
            named("id"),
        ];
        let problems: Vec<_> = (0..extractions.len())
            .map(|i| variable_problem(&extractions, i))
            .collect();
        assert_eq!(
            problems,
            [
                None,
                Some("An earlier extraction already sets token.".into()),
                Some("Variable names can’t contain braces or line breaks.".into()),
                None,
                None,
            ]
        );
    }
}
