//! Providers the user added: any server that speaks the OpenAI Chat
//! Completions API, kept by name in `~/.ramharness/providers.json`.
//!
//! The file holds addresses and model names, never keys. A provider's key is
//! read from the environment variable it names, by default
//! `RAMHARNESS_<NAME>_API_KEY`.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Deserialize;
use serde::Serialize;

use super::FAMILIES;
use super::Family;

const SCHEMA: &str = "ramharness.providers.v1";

/// One provider as the file keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Custom {
    /// What people see; the name in routes is its key in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub base_url: String,
    /// The environment variable that holds its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_env: Option<String>,
    /// Models to offer besides those the server lists. The first is the
    /// default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    schema: Option<String>,
    #[serde(default)]
    providers: BTreeMap<String, Custom>,
}

/// The variable that holds the key of the provider called `name`.
pub fn key_variable(name: &str) -> String {
    format!(
        "RAMHARNESS_{}_API_KEY",
        name.to_ascii_uppercase().replace('-', "_")
    )
}

fn path(home: &Path) -> PathBuf {
    home.join(".ramharness").join("providers.json")
}

/// The providers in `home`, or what is wrong with the file.
pub fn load(home: &Path) -> Result<BTreeMap<String, Custom>, String> {
    let path = path(home);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    let file: File =
        serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    if file
        .schema
        .as_deref()
        .is_some_and(|schema| schema != SCHEMA)
    {
        return Err(format!("{}: schema must be {SCHEMA:?}", path.display()));
    }
    for (name, custom) in &file.providers {
        check(name, custom).map_err(|why| format!("{}: {why}", path.display()))?;
    }
    Ok(file.providers)
}

fn check(name: &str, custom: &Custom) -> Result<(), String> {
    let fine = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !fine {
        return Err(format!(
            "{name:?} is not a provider name; use small letters, digits and -, starting with a letter"
        ));
    }
    if name == "echo" || FAMILIES.iter().any(|family| family.name == name) {
        return Err(format!("{name} is built in; choose another name"));
    }
    let address = reqwest::Url::parse(&custom.base_url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .ok_or_else(|| {
            format!(
                "{name}: {:?} is not an address; write it like https://api.example.com/v1",
                custom.base_url
            )
        })?;
    if !address.username().is_empty() || address.password().is_some() {
        return Err(format!("{name}: leave the key out of the address"));
    }
    Ok(())
}

/// The address as people paste it, down to the part before
/// `/chat/completions`.
fn base_of(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    ["/chat/completions", "/models"]
        .iter()
        .find_map(|end| address.strip_suffix(end))
        .unwrap_or(address)
        .trim_end_matches('/')
        .to_string()
}

fn save(home: &Path, providers: BTreeMap<String, Custom>) -> Result<(), String> {
    let path = path(home);
    let file = File {
        schema: Some(SCHEMA.to_string()),
        providers,
    };
    let text = serde_json::to_string_pretty(&file).map_err(|err| err.to_string())? + "\n";
    let next = path.with_extension("json.new");
    std::fs::create_dir_all(home.join(".ramharness"))
        .and_then(|()| std::fs::write(&next, text))
        .and_then(|()| std::fs::rename(&next, &path))
        .map_err(|err| format!("{}: {err}", path.display()))
}

/// Adds a provider, or replaces the one with that name.
pub fn put(home: &Path, name: &str, mut custom: Custom) -> Result<(), String> {
    custom.base_url = base_of(&custom.base_url);
    check(name, &custom)?;
    let mut providers = load(home)?;
    providers.insert(name.to_string(), custom);
    save(home, providers)
}

/// Forgets a provider. `false`: there was none.
pub fn remove(home: &Path, name: &str) -> Result<bool, String> {
    let mut providers = load(home)?;
    let was = providers.remove(name).is_some();
    if was {
        save(home, providers)?;
    }
    Ok(was)
}

/// The text for as long as the program runs. A provider's name is part of
/// every session, and there are only a handful.
fn kept(text: &str) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut all = KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(found) = all.get(text) {
        return found;
    }
    let new: &'static str = Box::leak(text.to_string().into_boxed_str());
    all.insert(new);
    new
}

/// The providers of `home` in the shape of the built-in ones.
pub(super) fn families(home: &Path) -> Result<Vec<Family>, String> {
    Ok(load(home)?
        .iter()
        .map(|(name, custom)| Family {
            name: kept(name),
            base_url: kept(&custom.base_url),
            base_url_env: "",
            key_env: Some(kept(
                &custom.key_env.clone().unwrap_or_else(|| key_variable(name)),
            )),
            // A server on this computer may need none; others say so.
            key_required: false,
            default_model: kept(custom.models.first().map_or("default", String::as_str)),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn at(address: &str) -> Custom {
        Custom {
            base_url: address.to_string(),
            ..Custom::default()
        }
    }

    #[test]
    fn a_provider_is_added_read_back_and_removed() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        assert!(load(home).unwrap().is_empty());
        let given = Custom {
            title: Some("Groq".to_string()),
            models: vec!["fast-1".to_string()],
            ..at("https://api.groq.example/openai/v1/chat/completions/")
        };
        put(home, "groq", given).unwrap();
        let family = families(home).unwrap()[0];
        assert_eq!(family.name, "groq");
        assert_eq!(family.base_url, "https://api.groq.example/openai/v1");
        assert_eq!(family.key_env, Some("RAMHARNESS_GROQ_API_KEY"));
        assert_eq!(family.default_model, "fast-1");
        assert!(remove(home, "groq").unwrap());
        assert!(!remove(home, "groq").unwrap());
    }

    #[test]
    fn names_and_addresses_are_checked() {
        let home = tempfile::tempdir().unwrap();
        for (name, address) in [
            ("nim", "https://a.example/v1"),
            ("echo", "https://a.example/v1"),
            ("My Server", "https://a.example/v1"),
            ("", "https://a.example/v1"),
            ("fine", "ftp://a.example"),
            ("fine", "a.example/v1"),
            ("fine", "https://user:pass@a.example/v1"),
        ] {
            assert!(
                put(home.path(), name, at(address)).is_err(),
                "{name} {address}"
            );
        }
        assert!(!path(home.path()).exists());
    }

    #[test]
    fn a_broken_file_is_named_and_left_alone() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".ramharness")).unwrap();
        std::fs::write(path(home.path()), "{ not json").unwrap();
        assert!(load(home.path()).unwrap_err().contains("providers.json"));
        assert!(put(home.path(), "a", at("https://a.example/v1")).is_err());
        assert_eq!(
            std::fs::read_to_string(path(home.path())).unwrap(),
            "{ not json"
        );
    }
}
