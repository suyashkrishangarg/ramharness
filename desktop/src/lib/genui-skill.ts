// Generative UI as a plugin skill: the engine lists one line, and the model loads the language
// reference only when it is about to draw something.

import reference from './genui-prompt.txt?raw';

export const GENUI_STUB = `# Drawing interfaces
This app can draw charts, comparison tables, forms and choices inside your reply, written in a language called openui-lang. When one would clearly help more than text, load the skill \`ramharness-desktop:generative-ui\` first: it has the syntax. Otherwise answer in Markdown; tables, math ($$...$$) and \`\`\`mermaid diagrams are drawn as they are.`;

/** Files of the plugin, written under ~/.ramharness/desktop/plugin. */
export const GENUI_PLUGIN: Record<string, string> = {
  '.claude-plugin/plugin.json': JSON.stringify({ name: 'ramharness-desktop', version: '1.0.0', description: 'What the ramharness desktop app can draw' }, null, 2),
  'skills/generative-ui/SKILL.md': `---
name: generative-ui
description: Draw a chart, comparison table, form, set of choices or small dashboard inside your reply. Load this before writing an openui-lang block.
---

${reference}`,
};
