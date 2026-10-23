# Fork patches

Every fork-level change to Codex is delivered as a patch here, against the pinned
base commit. See `docs/adr/` for the decision behind each one.

| Patch | Checkpoint | Base commit | ADR |
| --- | --- | --- | --- |
| `0001-c0.3-chat-completions.patch` | C0.3 | `f970f4be6783428af0d39527102917a5305c71d7` | `docs/adr/0001-chat-completions-wire.md` |
| `0002-c0.4-nim-provider.patch` | C0.4 | `f970f4be6783428af0d39527102917a5305c71d7` | `docs/adr/0002-nim-provider.md` |

Patches are sequential: apply `0001` first, then `0002`. `0002` was generated
against the tree with `0001` applied and its `git apply --check` was verified on
that tree.

Apply from the Codex repository root (the directory that contains `codex-rs/`):

~~~powershell
cd vendor\codex
git apply ..\..\patches\0001-c0.3-chat-completions.patch
git apply ..\..\patches\0002-c0.4-nim-provider.patch
~~~

At C1.1 the same patches are applied to the `engine/` copy. Verify a patch
matches a working tree before committing it:

~~~powershell
git apply --check -R ..\..\patches\0002-c0.4-nim-provider.patch
~~~
