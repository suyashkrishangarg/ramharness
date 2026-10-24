---
title: "Fork gate: keep the fork, bound the session/context seams"
author: Suyashkrishangarg
date: 2026-10-24
branch: main
id: l-a4a699bb
scope: repo
status: active
src: agent
touches:
  - PROGRESS.md
---

C0.7 kept the pinned Codex fork instead of starting a new kernel. The reason is
asymmetric cost: sandbox integration (MXC 954 production lines, Windows sandbox
25.3k, Linux 4.8k), process supervision (exec-server 37.9k), tools (29k),
MCP (rmcp 20.9k + codex-mcp 15.4k) and protocol (29.6k) already work, and C0.3
showed a new wire is a bounded 2.2k-line patch. A new kernel was estimated at
20-28 weeks to the first headless agent versus 8-10 weeks on the fork.

The coupled layers are not the sandbox. They are the session/context
(`ResponseItem` 1,636 matches in 125 core files), the OpenAI model catalogue
(`openai_models` 148 matches in 87 files) and the marketplace-shaped plugin
layer (core-plugins 26k production lines). Conditions of approval: C1.1 prunes
to an engine allowlist before rebranding; ResponseItem stays inside the
model/protocol boundary; context and prompts are replaced, not inherited; policy
wraps the sandbox; and fallback triggers are reviewed at C1.4.

Watch out when reproducing the metrics: match package directories with a
trailing separator, because `StartsWith("...\core")` also catches `core-api` and
`core-plugins`, and use ReadAllLines rather than Get-Content for LOC at this
scale. `scripts/fork-metrics.ps1` fixes both.
