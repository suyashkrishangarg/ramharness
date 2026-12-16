# ADR 0018 — Agent Skills

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, skills management)
**Owner:** Suyash

## Context

Claude Code, Codex and other agents share one skill format: a folder with a `SKILL.md` whose
YAML front matter has a `name` and a `description`, plus any files the instructions refer to.
Users already keep skills in `~/.claude/skills` and `~/.agents/skills`. ramharness had a
reserved prompt segment for a skills index (`ram-context`) but no skills.

## Decision

`ram-agent/src/skills.rs`, with progressive disclosure:

- **Discovery.** `.ramharness/skills`, `.claude/skills` and `.agents/skills`, under the
  workspace first, then the home folder. The first skill with a name wins, so a workspace skill
  overrides a home one. Names are `[A-Za-z0-9_-]`, at most 64 characters; a folder without
  valid front matter is skipped; at most 64 skills are listed.
- **Prompt.** One line per skill (`- name: description`, the description cut to 300
  characters), and the instruction to load a matching skill before starting.
- **The `skill` tool.** `{"name"}` returns the `SKILL.md` body and the list of bundled files;
  `{"name", "file"}` returns one bundled file (at most 256 KB). Paths are relative to the skill
  folder; absolute paths, `..` and links that resolve outside it are refused. The loop answers
  the tool itself, like `forget`, so skills in the home folder are readable without widening
  the sandbox, and only through this narrow door.
- Sessions with no skills get no index and no tool: nothing changes for them.

## Evidence

Unit tests: front matter with folded `>` blocks; workspace precedence over home; invalid skills
skipped; the body, bundled files, and refusal of `../`, absolute and drive paths. Loop test
`the_skill_tool_loads_instructions_into_the_conversation`: the index is in the prompt, the tool
is offered, and the body reaches the model.

Live (16 December 2026), a workspace skill saying changelog bullets start with `[RH-7]`, and
the prompt "Add an entry to CHANGELOG.md saying that model routing was added", which does not
mention the tag:

| Model | Loaded the skill | Result |
| --- | --- | --- |
| NIM `qwen/qwen4-35b-a3b` | yes, first call | `- [RH-7] added model routing`, appended |
| raminfer Qwen3.5-2B Q8_0 | no | `- model routing was added`, and it overwrote the existing bullet |

A 2B model does not act on the skills index. Small local models need either an escalation route
(ADR 0017) or a harness-side match of skills to the prompt; the second is a design decision
for the Lab ("decide the least" argues against it until data says otherwise).

## Open

- `ramharness skills list` and a skills panel for clients.
- Matching skills to the prompt for small models, if the Lab shows it helps.
- Skill scripts that run in the sandbox (today a skill's scripts are read, then run with the
  shell like any other command).
