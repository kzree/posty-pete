use serde_json::Value;

use super::Converter;
use crate::{
    openapi::{document::Version, warnings::Counted},
    request::{ApiKeyLocation, Auth},
};

enum SchemeAuth {
    Supported(Auth),
    Unsupported(String),
}

impl<'a> Converter<'a> {
    pub(super) fn collection_auth(&mut self, security: Option<&'a Value>) -> Auth {
        let Some(security) = security else {
            return Auth::None;
        };
        match self.requirement(security, None) {
            Ok(auth) => auth,
            Err(label) => {
                self.spec.warnings.note(format!(
                    "The API uses {label}, which isn't supported; the collection's auth was left empty."
                ));
                Auth::None
            }
        }
    }

    /// The auth for a security requirement list: the first alternative whose
    /// scheme is supported, or No auth for `[]`. `Err` names the unsupported
    /// scheme when there's nothing else. `label` names the operation, `None`
    /// for the global requirement.
    pub(super) fn requirement(
        &mut self,
        security: &'a Value,
        label: Option<&str>,
    ) -> Result<Auth, String> {
        let Some(alternatives) = security.as_array() else {
            return Ok(Auth::None);
        };
        let mut unsupported = None;
        let mut anonymous = false;
        for alternative in alternatives.iter().filter_map(Value::as_object) {
            let Some(name) = alternative.keys().next() else {
                anonymous = true;
                continue;
            };
            match self.scheme(name) {
                Some(SchemeAuth::Supported(auth)) => {
                    match label {
                        _ if alternative.len() == 1 => {}
                        Some(label) => self.spec.warnings.count(Counted::CombinedSchemes, label),
                        None => self.spec.warnings.note(
                            "The API requires several security schemes together; only the first was used.",
                        ),
                    }
                    self.add_auth_variables(&auth);
                    return Ok(auth);
                }
                Some(SchemeAuth::Unsupported(scheme)) => {
                    unsupported.get_or_insert(scheme);
                }
                None => {}
            }
        }
        match unsupported {
            Some(scheme) if !anonymous => Err(scheme),
            _ => Ok(Auth::None),
        }
    }

    fn scheme(&mut self, name: &str) -> Option<SchemeAuth> {
        let root = self.spec.root;
        let definitions = match self.version {
            Version::OpenApi3 { .. } => root
                .get("components")
                .and_then(|c| c.get("securitySchemes")),
            Version::Swagger2 => root.get("securityDefinitions"),
        };
        let Some(definition) = definitions.and_then(|definitions| definitions.get(name)) else {
            self.spec
                .warnings
                .note(format!("The security scheme \"{name}\" isn't defined."));
            return None;
        };
        let definition = self.spec.resolve(definition)?;
        let text = |key| {
            definition
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let auth = match text("type") {
            "apiKey" => {
                let location = match text("in") {
                    "header" => ApiKeyLocation::Header,
                    "query" => ApiKeyLocation::Query,
                    _ => return Some(SchemeAuth::Unsupported("an API key in a cookie".into())),
                };
                Auth::ApiKey {
                    key: text("name").to_string(),
                    value: "{{apiKey}}".into(),
                    location,
                }
            }
            "http" => match text("scheme").to_ascii_lowercase().as_str() {
                "bearer" => bearer(),
                "basic" => basic(),
                other => return Some(SchemeAuth::Unsupported(format!("HTTP {other} auth"))),
            },
            "basic" => basic(),
            "oauth2" => return Some(SchemeAuth::Unsupported("OAuth 2.0".into())),
            "openIdConnect" => return Some(SchemeAuth::Unsupported("OpenID Connect".into())),
            "mutualTLS" => return Some(SchemeAuth::Unsupported("mutual TLS".into())),
            other => {
                return Some(SchemeAuth::Unsupported(format!(
                    "the \"{other}\" security scheme"
                )));
            }
        };
        Some(SchemeAuth::Supported(auth))
    }

    fn add_auth_variables(&mut self, auth: &Auth) {
        let names: &[&'static str] = match auth {
            Auth::ApiKey { .. } => &["apiKey"],
            Auth::Bearer { .. } => &["token"],
            Auth::Basic { .. } => &["username", "password"],
            Auth::Inherit | Auth::None => &[],
        };
        for name in names {
            if !self.auth_variables.contains(name) {
                self.auth_variables.push(name);
            }
        }
    }
}

fn bearer() -> Auth {
    Auth::Bearer {
        token: "{{token}}".into(),
    }
}

fn basic() -> Auth {
    Auth::Basic {
        username: "{{username}}".into(),
        password: "{{password}}".into(),
    }
}
