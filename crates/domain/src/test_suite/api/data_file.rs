//! Data files for data-driven runs: CSV with a header row, or a JSON array
//! of flat objects. Each row is one iteration's variables.

use std::{fmt, fs, path::Path};

use serde_json::Value;

use super::RunVariables;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataFile {
    /// Variable names in file order; for JSON, every key in first-seen order.
    pub columns: Vec<String>,
    /// At least one. A JSON row defines only the keys it has.
    pub rows: Vec<RunVariables>,
}

/// The editor's look at a data file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataPreview {
    pub columns: Vec<String>,
    /// The first rows, a value per column; empty where a JSON row has none.
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataFileError {
    Read(String),
    Empty,
    NoRows,
    NotUtf8 {
        line: u64,
    },
    UnnamedColumn {
        column: usize,
    },
    DuplicateColumn(String),
    RaggedRow {
        line: u64,
        values: usize,
        columns: usize,
    },
    InvalidCsv(String),
    InvalidJson(String),
    NotAnArray,
    NotAnObject {
        row: usize,
    },
}

impl fmt::Display for DataFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(f, "Couldn't read the data file: {error}"),
            Self::Empty => write!(f, "The data file is empty"),
            Self::NoRows => write!(f, "The data file has no rows"),
            Self::NotUtf8 { line } => write!(f, "Line {line} of the data file isn't UTF-8 text"),
            Self::UnnamedColumn { column } => {
                write!(f, "Column {column} of the CSV header has no name")
            }
            Self::DuplicateColumn(name) => {
                write!(f, "The CSV header has the column \"{name}\" twice")
            }
            Self::RaggedRow {
                line,
                values,
                columns,
            } => write!(
                f,
                "Line {line} of the CSV file has {values} values, but the header has {columns} columns"
            ),
            Self::InvalidCsv(error) => write!(f, "Invalid CSV: {error}"),
            Self::InvalidJson(error) => write!(f, "Invalid JSON: {error}"),
            Self::NotAnArray => write!(f, "JSON data must be an array of objects"),
            Self::NotAnObject { row } => {
                write!(f, "Row {row} of the JSON data isn't an object")
            }
        }
    }
}

impl std::error::Error for DataFileError {}

impl DataFile {
    /// Reads and parses `path`: JSON if it ends in `.json`, CSV otherwise.
    /// Blocking file IO.
    pub fn load(path: &Path) -> Result<Self, DataFileError> {
        let bytes = fs::read(path).map_err(|error| DataFileError::Read(error.to_string()))?;
        let is_json = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
        if is_json {
            Self::from_json(&bytes)
        } else {
            Self::from_csv(&bytes)
        }
    }

    /// [`DataFile::load`], keeping the first `max_rows` rows. Blocking.
    pub fn preview(path: &Path, max_rows: usize) -> Result<DataPreview, DataFileError> {
        Self::load(path).map(|data| data.into_preview(max_rows))
    }

    pub fn into_preview(self, max_rows: usize) -> DataPreview {
        let rows = self
            .rows
            .iter()
            .take(max_rows)
            .map(|row| {
                self.columns
                    .iter()
                    .map(|column| row.get(column).cloned().unwrap_or_default())
                    .collect()
            })
            .collect();
        DataPreview {
            total_rows: self.rows.len(),
            columns: self.columns,
            rows,
        }
    }

    pub fn from_csv(bytes: &[u8]) -> Result<Self, DataFileError> {
        let mut reader = csv::ReaderBuilder::new().from_reader(bytes);
        let header = reader.headers().map_err(csv_error)?;
        if header.is_empty() {
            return Err(DataFileError::Empty);
        }
        let mut columns: Vec<String> = Vec::with_capacity(header.len());
        for (index, name) in header.iter().enumerate() {
            let name = name.trim();
            if name.is_empty() {
                return Err(DataFileError::UnnamedColumn { column: index + 1 });
            }
            if columns.iter().any(|c| c == name) {
                return Err(DataFileError::DuplicateColumn(name.to_owned()));
            }
            columns.push(name.to_owned());
        }
        let mut rows = Vec::new();
        for record in reader.records() {
            let record = record.map_err(csv_error)?;
            let row = columns
                .iter()
                .cloned()
                .zip(record.iter().map(str::to_owned))
                .collect();
            rows.push(row);
        }
        if rows.is_empty() {
            return Err(DataFileError::NoRows);
        }
        Ok(Self { columns, rows })
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, DataFileError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        if bytes.trim_ascii().is_empty() {
            return Err(DataFileError::Empty);
        }
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| DataFileError::InvalidJson(error.to_string()))?;
        let Value::Array(items) = value else {
            return Err(DataFileError::NotAnArray);
        };
        if items.is_empty() {
            return Err(DataFileError::NoRows);
        }
        let mut columns: Vec<String> = Vec::new();
        let mut rows = Vec::with_capacity(items.len());
        for (index, item) in items.into_iter().enumerate() {
            let Value::Object(object) = item else {
                return Err(DataFileError::NotAnObject { row: index + 1 });
            };
            let mut row = RunVariables::new();
            for (key, value) in object {
                let key = key.trim();
                if key.is_empty() {
                    continue;
                }
                if !columns.iter().any(|c| c == key) {
                    columns.push(key.to_owned());
                }
                row.insert(key.to_owned(), json_text(value));
            }
            rows.push(row);
        }
        Ok(Self { columns, rows })
    }
}

/// Strings as they are, `null` as nothing, anything else as JSON.
fn json_text(value: Value) -> String {
    match value {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn csv_error(error: csv::Error) -> DataFileError {
    match error.kind() {
        csv::ErrorKind::UnequalLengths {
            pos,
            expected_len,
            len,
        } => DataFileError::RaggedRow {
            line: pos.as_ref().map_or(0, csv::Position::line),
            values: *len as usize,
            columns: *expected_len as usize,
        },
        csv::ErrorKind::Utf8 { pos, .. } => DataFileError::NotUtf8 {
            line: pos.as_ref().map_or(0, csv::Position::line),
        },
        csv::ErrorKind::Io(error) => DataFileError::Read(error.to_string()),
        _ => DataFileError::InvalidCsv(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_support::TempDir;

    fn vars(pairs: &[(&str, &str)]) -> RunVariables {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn csv_handles_quotes_commas_newlines_and_crlf() {
        let csv = "\u{feff}user, password ,note\r\n\
                   alice,\"p,ss\",\"says \"\"hi\"\"\"\r\n\
                   bob,secret,\"two\r\nlines\"\r\n\
                   \r\n";
        let data = DataFile::from_csv(csv.as_bytes()).unwrap();
        assert_eq!(data.columns, ["user", "password", "note"]);
        assert_eq!(
            data.rows,
            [
                vars(&[
                    ("user", "alice"),
                    ("password", "p,ss"),
                    ("note", "says \"hi\"")
                ]),
                vars(&[
                    ("user", "bob"),
                    ("password", "secret"),
                    ("note", "two\r\nlines")
                ]),
            ]
        );
    }

    #[test]
    fn json_rows_turn_values_into_text_and_collect_every_key() {
        let json = r#"[
            {"user": "alice", "id": 7, "admin": true},
            {"user": "bob", "score": 1.5, "nick": null, "tags": ["a", "b"], "  ": "x"}
        ]"#;
        let data = DataFile::from_json(json.as_bytes()).unwrap();
        assert_eq!(
            data.columns,
            ["user", "id", "admin", "score", "nick", "tags"]
        );
        assert_eq!(
            data.rows,
            [
                vars(&[("user", "alice"), ("id", "7"), ("admin", "true")]),
                vars(&[
                    ("user", "bob"),
                    ("score", "1.5"),
                    ("nick", ""),
                    ("tags", r#"["a","b"]"#)
                ]),
            ]
        );
    }

    #[test]
    fn json_with_a_bom_parses() {
        let data = DataFile::from_json("\u{feff}[{\"user\": \"alice\"}]".as_bytes()).unwrap();
        assert_eq!(data.columns, ["user"]);
        assert_eq!(data.rows, [vars(&[("user", "alice")])]);
    }

    #[test]
    fn bad_csv_is_an_error() {
        let error = |csv: &str| DataFile::from_csv(csv.as_bytes()).unwrap_err();
        assert_eq!(error(""), DataFileError::Empty);
        assert_eq!(error("a,b\r\n"), DataFileError::NoRows);
        assert_eq!(
            error("a,b\n1,2\n3\n"),
            DataFileError::RaggedRow {
                line: 3,
                values: 1,
                columns: 2
            }
        );
        assert_eq!(
            error("a,,b\n1,2,3\n"),
            DataFileError::UnnamedColumn { column: 2 }
        );
        assert_eq!(
            error("a, a\n1,2\n"),
            DataFileError::DuplicateColumn("a".into())
        );
        assert_eq!(
            DataFile::from_csv(b"a\n\xff\n").unwrap_err(),
            DataFileError::NotUtf8 { line: 2 }
        );
    }

    #[test]
    fn bad_json_is_an_error() {
        let error = |json: &str| DataFile::from_json(json.as_bytes()).unwrap_err();
        assert_eq!(error("  \n"), DataFileError::Empty);
        assert_eq!(error("[]"), DataFileError::NoRows);
        assert_eq!(error("\u{feff}"), DataFileError::Empty);
        assert_eq!(error(r#"{"a": 1}"#), DataFileError::NotAnArray);
        assert_eq!(
            error(r#"[{"a": 1}, 2]"#),
            DataFileError::NotAnObject { row: 2 }
        );
        assert!(matches!(error("[{"), DataFileError::InvalidJson(_)));
    }

    #[test]
    fn load_picks_the_format_by_extension_and_previews_the_first_rows() {
        let dir = TempDir::new();
        fs::create_dir_all(dir.path()).unwrap();
        let csv = dir.path().join("users.csv");
        fs::write(&csv, "user,id\nalice,1\nbob,2\ncarol,3\n").unwrap();
        let json = dir.path().join("users.JSON");
        fs::write(&json, r#"[{"user": "alice"}, {"id": 2}]"#).unwrap();

        assert_eq!(
            DataFile::preview(&csv, 2).unwrap(),
            DataPreview {
                columns: vec!["user".into(), "id".into()],
                rows: vec![
                    vec!["alice".into(), "1".into()],
                    vec!["bob".into(), "2".into()]
                ],
                total_rows: 3,
            }
        );
        assert_eq!(
            DataFile::preview(&json, 5).unwrap().rows,
            [
                vec!["alice".to_owned(), String::new()],
                vec![String::new(), "2".into()]
            ]
        );

        let missing = DataFile::load(&dir.path().join("missing.csv")).unwrap_err();
        assert!(matches!(missing, DataFileError::Read(_)));
        assert!(
            missing
                .to_string()
                .starts_with("Couldn't read the data file: ")
        );
    }
}
