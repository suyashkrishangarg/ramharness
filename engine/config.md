# Engine configuration

Engine configuration lives in `$RAMYA_HOME/config.toml`, where `RAMYA_HOME`
defaults to `~/.ramya`. `RAMYA_HOME` wins over the deprecated `CODEX_HOME`
variable, which is still read during the fork transition.

The file is Codex-compatible TOML. The settings the engine uses first:

```toml
# Provider and model. `nim` is a built-in development provider preset that
# speaks the Chat Completions wire (`wire_api = "chat"`).
model = "nvidia/nemotron-3.5-super"
model_provider = "nim"

[model_providers.nim]
name = "NVIDIA NIM"
base_url = "https://integrate.api.nvidia.com/v1"
env_key = "NIM_API_KEY"
wire_api = "chat"
```

- `--config key=value` (`-c`) overrides any dotted config path.
- `ramya exec --help` lists the exec flags.
- The upstream configuration reference is intentionally not copied into the
  engine; the fork's own docs remain in the pinned evaluation clone.
