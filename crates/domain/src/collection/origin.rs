use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::request::Auth;

/// Where an imported collection came from, and what the import owns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionSource {
    pub kind: SourceKind,
    pub location: SourceLocation,
    /// The spec's `info.title` and `info.version`.
    pub title: String,
    pub version: String,
    #[serde(with = "rfc3339")]
    pub imported_at: DateTime<Utc>,
    /// The collection variables the import added: the name as key, and
    /// [`value_hash`] of the value as imported.
    #[serde(default)]
    pub variables: Vec<Origin>,
    /// [`auth_hash`] of the collection's auth as imported.
    pub auth_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    OpenApi,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceLocation {
    Url(String),
    File(PathBuf),
}

impl SourceLocation {
    /// The URL, or the file's name.
    pub fn label(&self) -> String {
        match self {
            Self::Url(url) => url.clone(),
            Self::File(path) => path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
        }
    }
}

/// What an imported item came from, and a hash of it as imported, which
/// tells whether it changed since.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub key: String,
    pub hash: String,
    /// Set on a request from an operation without a tag, which the import
    /// put at the top level.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untagged: bool,
}

mod rfc3339 {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(
        time: &DateTime<Utc>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&time.to_rfc3339())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<DateTime<Utc>, D::Error> {
        let text = String::deserialize(deserializer)?;
        DateTime::parse_from_rfc3339(&text)
            .map(|time| time.with_timezone(&Utc))
            .map_err(D::Error::custom)
    }
}

/// 64-bit FNV-1a, as 16 hex digits. Unlike `DefaultHasher`, stable across
/// Rust versions and runs, so it can be stored.
pub fn fnv1a(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The hash a collection variable's value is stored with in [`CollectionSource`].
pub fn value_hash(value: &str) -> String {
    fnv1a(value.as_bytes())
}

/// The hash collection auth is stored with in [`CollectionSource`]; Inherit
/// hashes as `None`, which it means on a collection.
pub fn auth_hash(auth: &Auth) -> String {
    let auth = match auth {
        Auth::Inherit => &Auth::None,
        auth => auth,
    };
    fnv1a(&serde_json::to_vec(auth).expect("auth serializes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::{Collection, Folder, SavedRequest, test_support::*};

    #[test]
    fn source_and_origins_round_trip() {
        let collection = imported_fixture();
        let value = serde_json::to_value(&collection).unwrap();
        assert_eq!(value["source"]["kind"], "OpenApi");
        assert_eq!(
            value["source"]["location"]["Url"],
            "https://example.com/openapi.json"
        );
        assert_eq!(value["source"]["imported_at"], "2026-11-12T10:00:00+00:00");
        assert_eq!(value["items"][0]["origin"]["key"], "pets");
        assert_eq!(value["items"][0]["items"][0]["origin"]["key"], "listPets");

        let loaded: Collection = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(loaded.source, collection.source);
        assert_eq!(serde_json::to_value(&loaded).unwrap(), value);

        let file = SourceLocation::File("/specs/pets.yaml".into());
        let value = serde_json::to_value(&file).unwrap();
        assert_eq!(value, serde_json::json!({"File": "/specs/pets.yaml"}));
    }

    #[test]
    fn source_labels_are_the_url_or_the_file_name() {
        let url = SourceLocation::Url("https://example.com/openapi.json".into());
        assert_eq!(url.label(), "https://example.com/openapi.json");
        let file = SourceLocation::File("/specs/pets.yaml".into());
        assert_eq!(file.label(), "pets.yaml");
        assert_eq!(SourceLocation::File("/".into()).label(), "/");
    }

    #[test]
    fn content_hashes_are_stable() {
        assert_eq!(fnv1a(b""), "cbf29ce484222325");
        assert_eq!(fnv1a(b"a"), "af63dc4c8601ec8c");
        let saved = SavedRequest::new("List pets", request("{{baseUrl}}/pets"));
        assert_eq!(saved.content_hash(), "154f5fe5c10aa76b");
        assert_eq!(Folder::new("pets").content_hash(), fnv1a(b"pets"));
        assert_eq!(auth_hash(&Auth::Inherit), auth_hash(&Auth::None));
        assert_eq!(auth_hash(&Auth::None), fnv1a(b"\"None\""));
    }

    #[test]
    fn content_hash_ignores_ids_and_origin_and_tracks_edits() {
        let saved = SavedRequest::new("R", request("example.com"));
        let mut copy = SavedRequest::new("R", request("example.com"));
        copy.origin = Some(Origin {
            key: "k".into(),
            hash: "h".into(),
            untagged: false,
        });
        assert_eq!(saved.content_hash(), copy.content_hash());
        copy.request.url.push('/');
        assert_ne!(saved.content_hash(), copy.content_hash());
        copy.request.url.pop();
        copy.name.push('!');
        assert_ne!(saved.content_hash(), copy.content_hash());
    }
}
