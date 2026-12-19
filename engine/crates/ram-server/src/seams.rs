//! Seam registry and runtime-generation wiring for `ram-server`.
//!
//! Bridges the server's concrete provider catalog (`ProviderSpec`) into
//! `ram-seams::Registry` and compiles a deterministic `RuntimeGeneration` for
//! each session via `ram-runtime::compile`.

use ram_runtime::CompileError;
use ram_runtime::Profile;
use ram_runtime::RuntimeGeneration;
use ram_seams::Provider;
use ram_seams::Registry as SeamRegistry;
use ram_seams::SeamKey;

use crate::provider::ProviderSpec;

/// Seam key for model providers (multi-provider seam).
pub const MODEL_SEAM: &str = "model";
/// Seam key for the active permission policy provider.
pub const POLICY_SEAM: &str = "policy";
/// Seam key for the active sandbox backend provider.
pub const SANDBOX_SEAM: &str = "sandbox";

/// Adapts a named model provider family to [`ram_seams::Provider`].
#[derive(Debug, Clone)]
pub struct ModelFamilyProvider {
    name: String,
}

impl ModelFamilyProvider {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Provider for ModelFamilyProvider {
    fn provider_name(&self) -> &str {
        &self.name
    }
}

/// Named provider for the policy seam (`default` or `managed:<key_id>`).
#[derive(Debug, Clone)]
pub struct PolicyProvider {
    name: String,
}

impl PolicyProvider {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Provider for PolicyProvider {
    fn provider_name(&self) -> &str {
        &self.name
    }
}

/// Named provider for the sandbox seam.
#[derive(Debug, Clone)]
pub struct SandboxProvider {
    name: String,
}

impl SandboxProvider {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Provider for SandboxProvider {
    fn provider_name(&self) -> &str {
        &self.name
    }
}

/// Builds the server's default seam registry with every built-in model
/// provider family, the active policy provider, and the sandbox provider.
pub fn build_registry(policy_name: &str, sandbox_name: &str) -> SeamRegistry {
    let mut registry = SeamRegistry::new();
    let model_seam = SeamKey::new(MODEL_SEAM);
    for name in ProviderSpec::names() {
        let _ = registry.register_multi(&model_seam, ModelFamilyProvider::new(name));
    }
    let _ = registry.register_single(&SeamKey::new(POLICY_SEAM), PolicyProvider::new(policy_name));
    let _ = registry.register_single(
        &SeamKey::new(SANDBOX_SEAM),
        SandboxProvider::new(sandbox_name),
    );
    registry
}

/// Compiles a deterministic [`RuntimeGeneration`] for a session.
pub fn compile_session_generation(
    registry: &SeamRegistry,
    profile_name: &str,
    model_provider: &str,
    policy_name: &str,
    sandbox_name: &str,
) -> Result<RuntimeGeneration, CompileError> {
    let profile = Profile::new(profile_name)
        .bind(MODEL_SEAM, model_provider)
        .bind(POLICY_SEAM, policy_name)
        .bind(SANDBOX_SEAM, sandbox_name);
    ram_runtime::compile(&profile, registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_registry_contains_every_provider_spec_family() {
        let registry = build_registry("default", "mxc");
        for name in ProviderSpec::names() {
            assert!(
                registry.has_provider(&SeamKey::new(MODEL_SEAM), name),
                "missing model seam provider: {name}"
            );
        }
        assert!(registry.has_provider(&SeamKey::new(POLICY_SEAM), "default"));
        assert!(registry.has_provider(&SeamKey::new(SANDBOX_SEAM), "mxc"));
    }

    #[test]
    fn session_generation_is_deterministic_and_changes_with_policy() {
        let r1 = build_registry("default", "mxc");
        let g1 = compile_session_generation(&r1, "standard", "echo", "default", "mxc")
            .expect("compile default");
        let g2 = compile_session_generation(&r1, "standard", "echo", "default", "mxc")
            .expect("compile repeat");
        assert_eq!(g1.id(), g2.id());

        let r2 = build_registry("managed:org-2026", "mxc");
        let g3 = compile_session_generation(&r2, "standard", "echo", "managed:org-2026", "mxc")
            .expect("compile managed");
        assert_ne!(g1.id(), g3.id());
    }

    #[test]
    fn unknown_model_provider_fails_generation_compile() {
        let registry = build_registry("default", "mxc");
        let err =
            compile_session_generation(&registry, "standard", "nonexistent", "default", "mxc")
                .expect_err("unknown provider must fail");
        assert!(matches!(err, CompileError::UnknownProvider { .. }));
    }
}
