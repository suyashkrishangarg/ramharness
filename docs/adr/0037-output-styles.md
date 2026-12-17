# ADR 0037: Output styles

Status: accepted, 18 December 2026

## Context

Claude Code's output styles change the main agent's system prompt for a kind of work:
- Explanatory explains as it goes;
- Learning leaves pieces for the user to write;
- custom styles can turn the agent into something other than a coding agent.

Styles are markdown files in `output-styles` folders, picked with the `outputStyle` setting, and
plugins can ship them. ramharness had only `--append-system-prompt`, which cannot remove the
coding rules and is not saved per project.

## Decision

- **Format** (`ram-agent/src/output_style.rs`): Claude Code's. Front matter gives `name`
  (default: the file name), `description` and `keep-coding-instructions` (default `false`). The
  body is the style, capped at 32 KB. Plugin styles get `${CLAUDE_PLUGIN_ROOT}` and related
  variables expanded.
- **Sources**, a later style replacing an earlier one of the same name (names match ignoring
  case):
  1. built-in `default`, `explanatory`, `learning`;
  2. `~/.claude/output-styles`, `~/.ramharness/output-styles`;
  3. plugins' `output-styles/`, or the manifest's `outputStyles`;
  4. the workspace's `.claude/output-styles`, `.ramharness/output-styles`.

  Workspace styles are read without project trust, like `AGENTS.md`: they are only prompt text,
  and they run nothing.
- **Choice:** the `outputStyle` setting. It is read from the user's `.claude` and `.ramharness`
  `settings.json`, then the workspace's `settings.json` and `settings.local.json` in both folders;
  the last one set wins. `--output-style` on `run` and `serve` overrides it.
  - An unknown name in the flag stops the session with the list of available styles.
  - An unknown name in the setting gives the default and a warning, so a stale setting does not
    break every run.
- **Effect** (`Profile::with_output_style`), applied right after the profile is built:
  - Without `keep-coding-instructions`, the standard profile's coding rules (now the constant
    `CODING_RULES`) are replaced by one neutral line. The tools stay.
  - The style follows as `Output style: <name>`.
  - The built-in styles keep the coding rules and add to them.
- **Subagents** keep the default style: they report to the parent agent, not to the user.
- `ramharness output-styles` lists every style with its source and marks the chosen one.

## Verification

- Unit tests:
  - discovery from home and workspace, and a workspace file replacing the built-in `learning`;
  - front matter fields;
  - settings precedence;
  - the flag overriding the setting;
  - `Default` giving no style;
  - errors for an unknown flag and a warning for an unknown setting;
  - the profile replacing or keeping the coding rules with its tools unchanged.
- CLI test `output_styles_list_built_in_plugin_and_workspace_styles_and_the_choice`: a plugin
  style, a workspace style and the setting's choice.
- Live, NIM Super VL:
  - A workspace style ("reply as a haiku", chosen in `.claude/settings.json`) fixed `calc.py`
    and replied with a haiku.
  - `--output-style explanatory` fixed it, checked it, and added a `★ Insight` note.
  - `--output-style pirate` stopped with the list of available styles.
