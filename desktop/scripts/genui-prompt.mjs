// Writes the OpenUI generative-UI prompt the desktop app appends to the
// engine's system prompt (--append-system-prompt-file). Regenerate after
// upgrading @openuidev/react-ui:  node scripts/genui-prompt.mjs
import { writeFileSync } from 'node:fs';
const { openuiLibrary, openuiPromptOptions } = await import('@openuidev/react-ui/genui-lib');

const preamble = [
  '# Generative UI',
  'This conversation is shown in a desktop app that can render interactive UI.',
  'Answer in normal Markdown as usual. When a visual or interactive answer would clearly help the user',
  '(comparisons, tables of results, charts of numbers, a set of choices, a short form, a status dashboard),',
  'you may add UI written in openui-lang inside a ```openui-lang fenced block, before or after your text.',
  'Never use openui-lang for code you write to files, for commands, or when plain text is enough.',
  'Use real data from your tools and the conversation; do not invent numbers about the user\'s project.',
  'Buttons that should continue the conversation use @ToAssistant("what the user chose").',
  'The rest of this section is the openui-lang reference.',
].join('\n');

const prompt = openuiLibrary.prompt({
  ...openuiPromptOptions,
  preamble,
  inlineMode: true,
  toolCalls: false,
  bindings: false,
});
writeFileSync(new URL('../src/lib/genui-prompt.txt', import.meta.url), prompt);
console.log(prompt.length, 'chars');
process.exit(0);
