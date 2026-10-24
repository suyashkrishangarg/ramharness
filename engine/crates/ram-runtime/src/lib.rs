//! Runtime generations and session pinning.
//!
//! A profile binds every seam to a provider. Compiling it against a registry
//! produces a [`RuntimeGeneration`] with a deterministic id. A session pins one
//! generation at creation and keeps it until it ends or migrates explicitly.

use ram_protocol::CURRENT_SCHEMA_VERSION;
use ram_protocol::PROTOCOL_NAME;
use ram_protocol::SchemaVersion;
use ram_seams::Registry;
use ram_seams::SeamKey;
use std::collections::BTreeMap;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// One seam-to-provider binding in a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderBinding {
    pub seam: SeamKey,
    pub provider: String,
}

impl ProviderBinding {
    pub fn new(seam: impl Into<String>, provider: impl Into<String>) -> Self {
        Self {
            seam: SeamKey::new(seam),
            provider: provider.into(),
        }
    }
}

/// Named set of bindings, assembled into a runtime generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub bindings: Vec<ProviderBinding>,
}

impl Profile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            bindings: Vec::new(),
        }
    }

    pub fn bind(mut self, seam: impl Into<String>, provider: impl Into<String>) -> Self {
        self.bindings.push(ProviderBinding::new(seam, provider));
        self
    }
}

/// Deterministic generation identity derived from the compiled descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GenerationId(u64);

impl GenerationId {
    fn from_descriptor(descriptor: &str) -> Self {
        // FNV-1a 64 keeps the id stable across Rust releases without pulling
        // in a hashing crate.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for byte in descriptor.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self(hash)
    }

    pub fn to_hex(self) -> String {
        format!("{:016x}", self.0)
    }
}

impl std::fmt::Display for GenerationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeGeneration {
    id: GenerationId,
    profile: String,
    protocol: SchemaVersion,
    bindings: BTreeMap<SeamKey, String>,
    created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CompileError {
    #[error("profile `{profile}` has no provider bindings")]
    EmptyProfile { profile: String },
    #[error("profile `{profile}` binds seam `{seam}` more than once")]
    DuplicateBinding { profile: String, seam: String },
    #[error(
        "profile `{profile}` binds seam `{seam}` to provider `{provider}`, which the registry does not hold"
    )]
    UnknownProvider {
        profile: String,
        seam: String,
        provider: String,
    },
}

/// Compiles a profile into an immutable runtime generation.
pub fn compile(profile: &Profile, registry: &Registry) -> Result<RuntimeGeneration, CompileError> {
    if profile.bindings.is_empty() {
        return Err(CompileError::EmptyProfile {
            profile: profile.name.clone(),
        });
    }

    let mut bindings = BTreeMap::new();
    for binding in &profile.bindings {
        if bindings
            .insert(binding.seam.clone(), binding.provider.clone())
            .is_some()
        {
            return Err(CompileError::DuplicateBinding {
                profile: profile.name.clone(),
                seam: binding.seam.as_str().to_string(),
            });
        }
    }

    for (seam, provider) in &bindings {
        if !registry.has_provider(seam, provider) {
            return Err(CompileError::UnknownProvider {
                profile: profile.name.clone(),
                seam: seam.as_str().to_string(),
                provider: provider.clone(),
            });
        }
    }

    let descriptor = descriptor(&profile.name, &bindings);
    Ok(RuntimeGeneration {
        id: GenerationId::from_descriptor(&descriptor),
        profile: profile.name.clone(),
        protocol: CURRENT_SCHEMA_VERSION,
        bindings,
        created_at_ms: unix_time_ms(),
    })
}

fn descriptor(profile: &str, bindings: &BTreeMap<SeamKey, String>) -> String {
    let mut descriptor = format!("{PROTOCOL_NAME}/{CURRENT_SCHEMA_VERSION}\nprofile={profile}\n");
    for (seam, provider) in bindings {
        descriptor.push_str(seam.as_str());
        descriptor.push('=');
        descriptor.push_str(provider);
        descriptor.push('\n');
    }
    descriptor
}

impl RuntimeGeneration {
    pub fn id(&self) -> GenerationId {
        self.id
    }

    pub fn id_hex(&self) -> String {
        self.id.to_hex()
    }

    pub fn profile_name(&self) -> &str {
        &self.profile
    }

    pub fn protocol(&self) -> SchemaVersion {
        self.protocol
    }

    pub fn created_at_ms(&self) -> i64 {
        self.created_at_ms
    }

    pub fn binding(&self, seam: &SeamKey) -> Option<&str> {
        self.bindings.get(seam).map(std::string::String::as_str)
    }

    pub fn bindings(&self) -> impl Iterator<Item = (&SeamKey, &str)> {
        self.bindings
            .iter()
            .map(|(seam, provider)| (seam, provider.as_str()))
    }
}

/// A session pins the generation it was created with.
#[derive(Debug, Clone)]
pub struct Session {
    id: String,
    generation: RuntimeGeneration,
}

impl Session {
    pub fn start(generation: RuntimeGeneration) -> Self {
        Self {
            id: Uuid::now_v7().to_string(),
            generation,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn generation(&self) -> &RuntimeGeneration {
        &self.generation
    }

    /// Swaps the pinned generation. Existing sessions never move implicitly.
    pub fn migrate(&mut self, generation: RuntimeGeneration) {
        self.generation = generation;
    }
}

fn unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use ram_seams::Provider;

    #[derive(Debug)]
    struct Named(&'static str);

    impl Provider for Named {
        fn provider_name(&self) -> &str {
            self.0
        }
    }

    fn registry() -> Registry {
        let mut registry = Registry::new();
        registry
            .register_single(&SeamKey::new("model"), Named("nim"))
            .expect("register model");
        registry
            .register_multi(&SeamKey::new("tools"), Named("read"))
            .expect("register read");
        registry
            .register_multi(&SeamKey::new("tools"), Named("grep"))
            .expect("register grep");
        registry
    }

    fn profile() -> Profile {
        Profile::new("dev")
            .bind("model", "nim")
            .bind("tools", "read")
    }

    #[test]
    fn compiles_a_profile_into_a_generation() {
        let generation = compile(&profile(), &registry()).expect("compile profile");
        assert_eq!(generation.profile_name(), "dev");
        assert_eq!(generation.protocol(), CURRENT_SCHEMA_VERSION);
        assert_eq!(generation.binding(&SeamKey::new("model")), Some("nim"));
        assert_eq!(generation.bindings().count(), 2);
        assert!(!generation.id_hex().is_empty());
    }

    #[test]
    fn generation_id_is_order_independent_and_content_addressed() {
        let first = compile(&profile(), &registry()).expect("compile profile");
        let reversed = Profile::new("dev")
            .bind("tools", "read")
            .bind("model", "nim");
        let second = compile(&reversed, &registry()).expect("compile reversed profile");
        assert_eq!(first.id(), second.id());

        let mut other_registry = Registry::new();
        other_registry
            .register_single(&SeamKey::new("model"), Named("other"))
            .expect("register other model");
        let other_provider = compile(&Profile::new("dev").bind("model", "other"), &other_registry)
            .expect("compile other provider");
        assert_ne!(first.id(), other_provider.id());

        let other_profile = compile(
            &Profile::new("staging")
                .bind("model", "nim")
                .bind("tools", "read"),
            &registry(),
        )
        .expect("compile other profile");
        assert_ne!(first.id(), other_profile.id());
    }

    #[test]
    fn invalid_profiles_are_rejected() {
        let registry = registry();
        let err = compile(&Profile::new("empty"), &registry).expect_err("empty profile");
        assert_eq!(
            err,
            CompileError::EmptyProfile {
                profile: "empty".to_string()
            }
        );

        let duplicate = Profile::new("dup")
            .bind("model", "nim")
            .bind("model", "nim");
        let err = compile(&duplicate, &registry).expect_err("duplicate binding");
        assert_eq!(
            err,
            CompileError::DuplicateBinding {
                profile: "dup".to_string(),
                seam: "model".to_string(),
            }
        );

        let unknown = Profile::new("dev").bind("model", "missing");
        let err = compile(&unknown, &registry).expect_err("unknown provider");
        assert_eq!(
            err,
            CompileError::UnknownProvider {
                profile: "dev".to_string(),
                seam: "model".to_string(),
                provider: "missing".to_string(),
            }
        );
    }

    #[test]
    fn a_session_keeps_its_generation_until_it_migrates() {
        let registry = registry();
        let first = compile(&profile(), &registry).expect("compile first");
        let mut session = Session::start(first);
        let pinned = session.generation().id();

        let second =
            compile(&Profile::new("next").bind("model", "nim"), &registry).expect("compile second");
        assert_ne!(pinned, second.id());
        assert_eq!(session.generation().id(), pinned);

        let second_id = second.id();
        session.migrate(second);
        assert_eq!(session.generation().id(), second_id);
        assert!(!session.id().is_empty());
    }
}
