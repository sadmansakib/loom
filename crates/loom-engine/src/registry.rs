//! Named custom providers: a small registry file beside the state database.
//!
//! `--provider custom` points the generic adapter at one endpoint at a
//! time. A team with several OpenAI-compatible gateways needs each under
//! its own name (`loom run --provider orcarouter …`), so `loom provider
//! add` records name → URLs here and the engine routes unknown names
//! through the same custom adapter with the recorded endpoint. The auth
//! store was already name-generic; this registry adds the name → URL leg
//! the adapter needed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One named gateway: the chat endpoint, plus the catalog endpoint when
/// it differs from `{base_url}/models`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryEntry {
    /// Chat API base URL; `chat/completions` is appended.
    pub base_url: String,
    /// Model-catalog URL; `None` means `{base_url}/models`.
    pub models_url: Option<String>,
    /// Extra HTTP headers sent on every chat request — attribution
    /// (`X-Title`) and correlation pairs the gateway can log, the
    /// counterpart of the identity headers hosted adapters send for
    /// themselves. `default` keeps entries written before this field
    /// loadable unchanged.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

#[must_use]
/// The registry file beside the database, alongside the catalog caches.
pub fn registry_path(db_path: &Path) -> PathBuf {
    db_path.with_file_name("providers.json")
}

/// The registered custom providers, name-ordered.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ProviderRegistry {
    providers: BTreeMap<String, RegistryEntry>,
}

impl ProviderRegistry {
    #[must_use]
    /// Reads the registry; an absent or unreadable file reads as empty —
    /// the same tolerance the catalog caches apply.
    pub fn load(db_path: &Path) -> Self {
        let Ok(body) = std::fs::read_to_string(registry_path(db_path)) else {
            return Self::default();
        };
        let mut registry = serde_json::from_str(&body).unwrap_or_else(|error| {
            tracing::warn!(%error, "ignoring an unreadable provider registry");
            // Registry entries are user-authored, unlike the derived
            // catalog caches: keep the bytes for recovery so a later
            // `provider add` save cannot silently wipe them.
            let _ = std::fs::copy(
                registry_path(db_path),
                registry_path(db_path).with_extension("invalid"),
            );
            Self::default()
        });
        // Enforce on read the same contract `provider add` checks: an
        // entry shadowing a built-in adapter half-merges with it (its URL
        // overrides the builtin, its auth does not) and strands picker
        // selections that can never open the engine.
        registry.providers.retain(|name, _| match validate_name(name) {
            Ok(()) => true,
            Err(reason) => {
                tracing::warn!(name, reason = %reason, "ignoring an invalid provider registry entry");
                false
            }
        });
        registry
    }

    /// Writes the registry, creating the parent directory as needed.
    ///
    /// # Errors
    ///
    /// Returns [`std::io::Error`] when the parent directory cannot be
    /// created, the registry cannot serialize, or the write fails.
    pub fn save(&self, db_path: &Path) -> std::io::Result<()> {
        let path = registry_path(db_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, body)
    }

    #[must_use]
    /// The entry registered under `name`, if any.
    pub fn get(&self, name: &str) -> Option<&RegistryEntry> {
        self.providers.get(name)
    }

    /// All entries in name order.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &RegistryEntry)> {
        self.providers
            .iter()
            .map(|(name, entry)| (name.as_str(), entry))
    }

    /// Inserts or replaces the entry under `name`.
    pub fn upsert(&mut self, name: &str, entry: RegistryEntry) {
        self.providers.insert(name.to_owned(), entry);
    }

    /// Removes the entry under `name`; reports whether one existed.
    pub fn remove(&mut self, name: &str) -> bool {
        self.providers.remove(name).is_some()
    }
}

/// Built-in adapter names a registry entry must not shadow — a shadowed
/// adapter would be unreachable, or the registry entry ignored.
pub const BUILTIN_PROVIDERS: &[&str] = &[
    "deepseek",
    "anthropic",
    "openrouter",
    "glm",
    "nvidia",
    "groq",
    "custom",
];

/// A registry name must be lowercase kebab (`[a-z0-9-]`, starting with a
/// letter) and not built-in, so [`env_var_name`] yields one valid,
/// unambiguous variable per name.
///
/// # Errors
///
/// Returns the rejection reason when `name` is not lowercase kebab or
/// collides with a built-in provider.
pub fn validate_name(name: &str) -> Result<(), String> {
    let well_formed = name
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !well_formed {
        return Err(format!(
            "`{name}`: names are lowercase letters, digits, and hyphens, starting with a letter"
        ));
    }
    if BUILTIN_PROVIDERS.contains(&name) {
        return Err(format!("`{name}` is a built-in provider"));
    }
    Ok(())
}

#[must_use]
/// The environment variable a named provider falls back to:
/// `orcarouter` → `ORCAROUTER_API_KEY`, `my-gateway` → `MY_GATEWAY_API_KEY`.
pub fn env_var_name(name: &str) -> String {
    format!("{}_API_KEY", name.to_ascii_uppercase().replace('-', "_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("loom-engine-registry-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join("loom.db")
    }

    #[test]
    fn round_trips_through_the_file() {
        let db_path = scratch("roundtrip");
        let mut registry = ProviderRegistry::default();
        registry.upsert(
            "orcarouter",
            RegistryEntry {
                base_url: "https://api.orcarouter.ai/v1".to_owned(),
                models_url: None,
                headers: BTreeMap::from([("X-Title".to_owned(), "loom".to_owned())]),
            },
        );
        registry.save(&db_path).expect("saves");

        let loaded = ProviderRegistry::load(&db_path);
        let entry = loaded.get("orcarouter").expect("registered");
        assert_eq!(entry.base_url, "https://api.orcarouter.ai/v1");
        assert_eq!(
            entry.headers.get("X-Title").map(String::as_str),
            Some("loom")
        );
        assert!(loaded.get("other").is_none());
        let _ = std::fs::remove_dir_all(db_path.parent().expect("parent"));
    }

    #[test]
    fn entries_written_before_headers_load_with_none() {
        let db_path = scratch("pre-headers");
        std::fs::write(
            registry_path(&db_path),
            br#"{"providers":{"acme":{"base_url":"https://gw.test/v1","models_url":null}}}"#,
        )
        .expect("writes");
        let entry = ProviderRegistry::load(&db_path)
            .get("acme")
            .expect("loads")
            .clone();
        assert!(entry.headers.is_empty());
        let _ = std::fs::remove_dir_all(db_path.parent().expect("parent"));
    }

    #[test]
    fn load_drops_entries_shadowing_builtin_adapters() {
        let db_path = scratch("builtin-shadow");
        std::fs::write(
            registry_path(&db_path),
            br#"{"providers":{"custom":{"base_url":"https://gw.test/v1","models_url":null},"kilo":{"base_url":"https://kilo.test/v1","models_url":null}}}"#,
        )
        .expect("writes");
        let loaded = ProviderRegistry::load(&db_path);
        assert!(
            loaded.get("custom").is_none(),
            "a builtin-shadowing entry must be dropped on load"
        );
        assert!(loaded.get("kilo").is_some(), "valid entries survive");
        let _ = std::fs::remove_dir_all(db_path.parent().expect("parent"));
    }

    #[test]
    fn absent_or_corrupt_file_reads_as_empty() {
        let db_path = scratch("absent");
        assert!(ProviderRegistry::load(&db_path).entries().next().is_none());

        let path = registry_path(&db_path);
        std::fs::write(&path, b"not json").expect("writes");
        std::fs::write(&path, b"not json").expect("writes");
        assert!(ProviderRegistry::load(&db_path).entries().next().is_none());
        // The unreadable bytes are kept for recovery, not wiped by the
        // next `provider add` save.
        let salvaged = registry_path(&db_path).with_extension("invalid");
        assert!(std::fs::read(&salvaged).is_ok_and(|bytes| bytes == b"not json"));
        let _ = std::fs::remove_dir_all(db_path.parent().expect("parent"));
    }

    #[test]
    fn remove_reports_whether_an_entry_existed() {
        let mut registry = ProviderRegistry::default();
        registry.upsert(
            "one",
            RegistryEntry {
                base_url: String::new(),
                models_url: None,
                headers: BTreeMap::new(),
            },
        );
        assert!(registry.remove("one"));
        assert!(!registry.remove("one"));
    }

    #[test]
    fn names_reject_builtins_and_bad_characters() {
        assert!(validate_name("orcarouter").is_ok());
        assert!(validate_name("my-gateway").is_ok());
        assert!(validate_name("gpt2").is_ok());
        for bad in ["", "Custom", "custom", "deepseek", "-x", "a_b", "a b", "1a"] {
            assert!(validate_name(bad).is_err(), "`{bad}` should be rejected");
        }
    }

    #[test]
    fn env_var_names_follow_the_provider_name() {
        assert_eq!(env_var_name("orcarouter"), "ORCAROUTER_API_KEY");
        assert_eq!(env_var_name("my-gateway"), "MY_GATEWAY_API_KEY");
    }
}
