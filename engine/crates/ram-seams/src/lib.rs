//! Seam definitions, providers and the typed registry.
//!
//! A seam is a named capability with one definition, one or more providers and
//! consumers that depend only on the definition. The registry holds provider
//! instances during assembly; [`crate::Registry`] is deliberately not a global:
//! a runtime generation owns one registry.

use std::any::Any;
use std::any::TypeId;
use std::any::type_name;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Stable identifier for a seam, such as `model` or `tools`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SeamKey(String);

impl SeamKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SeamKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Every provider names itself so multi-provider seams can be looked up.
pub trait Provider: Send + Sync {
    fn provider_name(&self) -> &str;
}

struct ProviderSlot {
    name: String,
    type_id: TypeId,
    type_name: &'static str,
    value: Arc<dyn Any + Send + Sync>,
}

impl ProviderSlot {
    fn new<T: Provider + 'static>(provider: T) -> Self {
        // The name is captured before the provider is type-erased; it is the
        // lookup key for multi-provider seams and part of the generation
        // descriptor.
        let name = provider.provider_name().to_string();
        Self {
            name,
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>(),
            value: Arc::new(provider),
        }
    }
}

struct SeamEntry {
    single: bool,
    providers: BTreeMap<String, ProviderSlot>,
}

impl SeamEntry {
    fn single(provider: ProviderSlot) -> Self {
        let name = provider.name.clone();
        Self {
            single: true,
            providers: BTreeMap::from([(name, provider)]),
        }
    }

    fn multi() -> Self {
        Self {
            single: false,
            providers: BTreeMap::new(),
        }
    }
}

/// Typed registry of seam providers.
#[derive(Default)]
pub struct Registry {
    seams: BTreeMap<SeamKey, SeamEntry>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("seams", &self.seams.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("seam `{seam}` already holds a single provider")]
    DuplicateSingleProvider { seam: String },
    #[error("seam `{seam}` already holds a provider named `{provider}`")]
    DuplicateNamedProvider { seam: String, provider: String },
    #[error("seam `{seam}` has no provider")]
    MissingProvider { seam: String },
    #[error("seam `{seam}` has no provider named `{provider}`")]
    MissingNamedProvider { seam: String, provider: String },
    #[error("seam `{seam}` is multi-provider; request a provider by name")]
    AmbiguousProvider { seam: String },
    #[error("seam `{seam}` holds `{actual}`, not `{expected}`")]
    TypeMismatch {
        seam: String,
        expected: &'static str,
        actual: &'static str,
    },
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the only provider for a single-slot seam.
    pub fn register_single<T>(&mut self, seam: &SeamKey, provider: T) -> Result<(), RegistryError>
    where
        T: Provider + 'static,
    {
        if self.seams.contains_key(seam) {
            return Err(RegistryError::DuplicateSingleProvider {
                seam: seam.as_str().to_string(),
            });
        }
        self.seams
            .insert(seam.clone(), SeamEntry::single(ProviderSlot::new(provider)));
        Ok(())
    }

    /// Registers one named provider on a multi-provider seam.
    pub fn register_multi<T>(&mut self, seam: &SeamKey, provider: T) -> Result<(), RegistryError>
    where
        T: Provider + 'static,
    {
        let slot = ProviderSlot::new(provider);
        let entry = self
            .seams
            .entry(seam.clone())
            .or_insert_with(SeamEntry::multi);
        if entry.single {
            return Err(RegistryError::DuplicateSingleProvider {
                seam: seam.as_str().to_string(),
            });
        }
        if entry.providers.contains_key(&slot.name) {
            return Err(RegistryError::DuplicateNamedProvider {
                seam: seam.as_str().to_string(),
                provider: slot.name,
            });
        }
        entry.providers.insert(slot.name.clone(), slot);
        Ok(())
    }

    pub fn get_single<T>(&self, seam: &SeamKey) -> Result<Arc<T>, RegistryError>
    where
        T: Provider + 'static,
    {
        let entry = self.seams.get(seam).ok_or_else(|| missing(seam))?;
        if !entry.single {
            return Err(RegistryError::AmbiguousProvider {
                seam: seam.as_str().to_string(),
            });
        }
        let slot = entry
            .providers
            .values()
            .next()
            .ok_or_else(|| missing(seam))?;
        downcast(seam, slot)
    }

    pub fn get_multi<T>(&self, seam: &SeamKey, provider: &str) -> Result<Arc<T>, RegistryError>
    where
        T: Provider + 'static,
    {
        let entry = self.seams.get(seam).ok_or_else(|| missing(seam))?;
        let slot =
            entry
                .providers
                .get(provider)
                .ok_or_else(|| RegistryError::MissingNamedProvider {
                    seam: seam.as_str().to_string(),
                    provider: provider.to_string(),
                })?;
        downcast(seam, slot)
    }

    pub fn contains(&self, seam: &SeamKey) -> bool {
        self.seams.contains_key(seam)
    }

    pub fn has_provider(&self, seam: &SeamKey, provider: &str) -> bool {
        self.seams
            .get(seam)
            .is_some_and(|entry| entry.providers.contains_key(provider))
    }

    pub fn provider_names(&self, seam: &SeamKey) -> Option<Vec<&str>> {
        self.seams.get(seam).map(|entry| {
            entry
                .providers
                .keys()
                .map(std::string::String::as_str)
                .collect()
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = &SeamKey> {
        self.seams.keys()
    }

    pub fn len(&self) -> usize {
        self.seams.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seams.is_empty()
    }
}

fn missing(seam: &SeamKey) -> RegistryError {
    RegistryError::MissingProvider {
        seam: seam.as_str().to_string(),
    }
}

fn downcast<T>(seam: &SeamKey, slot: &ProviderSlot) -> Result<Arc<T>, RegistryError>
where
    T: Provider + 'static,
{
    if slot.type_id != TypeId::of::<T>() {
        return Err(RegistryError::TypeMismatch {
            seam: seam.as_str().to_string(),
            expected: type_name::<T>(),
            actual: slot.type_name,
        });
    }
    slot.value
        .clone()
        .downcast::<T>()
        .map_err(|_| RegistryError::TypeMismatch {
            seam: seam.as_str().to_string(),
            expected: type_name::<T>(),
            actual: slot.type_name,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[derive(Debug)]
    struct Model {
        name: &'static str,
    }

    impl Provider for Model {
        fn provider_name(&self) -> &str {
            self.name
        }
    }

    #[derive(Debug)]
    struct Tool {
        name: &'static str,
    }

    impl Provider for Tool {
        fn provider_name(&self) -> &str {
            self.name
        }
    }

    #[test]
    fn registers_and_resolves_a_single_provider() {
        let mut registry = Registry::new();
        let seam = SeamKey::new("model");
        registry
            .register_single(&seam, Model { name: "nim" })
            .expect("register model");

        let model = registry.get_single::<Model>(&seam).expect("resolve model");
        assert_eq!(model.provider_name(), "nim");
        assert_eq!(registry.provider_names(&seam), Some(vec!["nim"]));
        assert!(registry.has_provider(&seam, "nim"));
        assert!(!registry.has_provider(&seam, "openai"));
    }

    #[test]
    fn rejects_a_second_single_provider() {
        let mut registry = Registry::new();
        let seam = SeamKey::new("model");
        registry
            .register_single(&seam, Model { name: "nim" })
            .expect("register model");
        let err = registry
            .register_single(&seam, Model { name: "other" })
            .expect_err("duplicate single slot must fail");
        assert_eq!(
            err,
            RegistryError::DuplicateSingleProvider {
                seam: "model".to_string()
            }
        );
    }

    #[test]
    fn missing_and_mistyped_providers_are_errors() {
        let mut registry = Registry::new();
        let model = SeamKey::new("model");
        let other = SeamKey::new("other");

        assert_eq!(
            registry.get_single::<Model>(&model).expect_err("empty"),
            RegistryError::MissingProvider {
                seam: "model".to_string()
            }
        );

        registry
            .register_single(&model, Model { name: "nim" })
            .expect("register model");
        let err = registry
            .get_single::<Tool>(&model)
            .expect_err("type mismatch must fail");
        assert!(matches!(err, RegistryError::TypeMismatch { .. }));
        assert!(!registry.contains(&other));
    }

    #[test]
    fn multi_provider_seams_resolve_by_name() {
        let mut registry = Registry::new();
        let seam = SeamKey::new("tools");
        registry
            .register_multi(&seam, Tool { name: "read" })
            .expect("register read");
        registry
            .register_multi(&seam, Tool { name: "grep" })
            .expect("register grep");

        let read = registry
            .get_multi::<Tool>(&seam, "read")
            .expect("resolve read");
        assert_eq!(read.provider_name(), "read");
        assert_eq!(registry.provider_names(&seam), Some(vec!["grep", "read"]));

        let err = registry
            .get_single::<Tool>(&seam)
            .expect_err("multi seam needs a name");
        assert_eq!(
            err,
            RegistryError::AmbiguousProvider {
                seam: "tools".to_string()
            }
        );

        let err = registry
            .get_multi::<Tool>(&seam, "write")
            .expect_err("unknown provider");
        assert_eq!(
            err,
            RegistryError::MissingNamedProvider {
                seam: "tools".to_string(),
                provider: "write".to_string(),
            }
        );
    }

    #[test]
    fn duplicate_provider_names_are_rejected() {
        let mut registry = Registry::new();
        let seam = SeamKey::new("tools");
        registry
            .register_multi(&seam, Tool { name: "read" })
            .expect("register read");
        let err = registry
            .register_multi(&seam, Tool { name: "read" })
            .expect_err("duplicate name must fail");
        assert_eq!(
            err,
            RegistryError::DuplicateNamedProvider {
                seam: "tools".to_string(),
                provider: "read".to_string(),
            }
        );
    }
}
