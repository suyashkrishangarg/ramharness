// Writes the OpenUI generative-UI reference the desktop app gives the engine as a skill
// (src/lib/genui-skill.ts). Regenerate after
// upgrading @openuidev/react-ui:  node scripts/genui-prompt.mjs
//
// The model reads it before it draws, so it lists only the components a chat answer usually needs.
// The renderer (src/components/GenUI.tsx) still knows the whole library, so a model that uses
// another component is still drawn.
import { writeFileSync } from 'node:fs';
const { openuiLibrary, openuiPromptOptions } = await import('@openuidev/react-ui/genui-lib');

/** Left out of the prompt (not out of the renderer). */
const REMOVE = [
  // Card blocks and their items.
  'SnippetCardBlock', 'SnippetCardItem', 'OverviewCardBlock', 'OverviewCardItem', 'ContextCardBlock',
  'ContextCardItem', 'CompositeCardBlock', 'CompositeCardItem', 'VisualCardBlock', 'VisualCardItem',
  'Text', 'BoldText', 'IconText', 'ImageText', 'ImageTextLarge', 'MetricIndicatorInline',
  'MetricIndicatorWithStrikethrough',
  // Less common charts.
  'ScatterChart', 'ScatterSeries', 'Point', 'RadarChart', 'RadialChart', 'SingleStackedBarChart', 'Slice',
  // Need $bindings or state, which this app does not turn on.
  'EditableTable', 'Modal', 'Carousel',
  // Richer inputs and lists.
  'DatePicker', 'Slider', 'Chips', 'ChipItem', 'OptionCards', 'OptionCard', 'SwitchGroup', 'SwitchItem',
  'ListBlock', 'ListItem', 'IconButton', 'ImageBlock', 'ImageGallery', 'EntityList',
];

const preamble = [
  '# Generative UI',
  'This conversation is shown in a desktop app that can render interactive UI.',
  'Answer in normal Markdown as usual. When a visual or interactive answer would clearly help the user',
  '(comparisons, tables of results, charts of numbers, a set of choices, a short form, a status dashboard),',
  'you may add UI written in openui-lang inside a ```openui-lang fenced block, before or after your text.',
  'Write that block directly in your reply. Never save openui-lang to a file in the workspace, and never use it',
  'for code you write to files, for commands, or when plain text is enough.',
  'Chart labels are always quoted strings, even for numbers and years: LineChart(["1", "2", "3"], ...) or',
  '["2024", "2025"], never [1, 2, 3]. A chart with unquoted labels is not drawn.',
  'Use real data from your tools and the conversation; do not invent numbers about the user\'s project.',
  'Buttons that should continue the conversation use @ToAssistant("what the user chose");',
  'links use @OpenUrl("https://...").',
  'The rest of this section is the openui-lang reference.',
].join('\n');

const library = openuiLibrary.extend({ components: { remove: REMOVE } });
const mentions = (text) => REMOVE.some((name) => new RegExp(`\\b${name}\\b`).test(text));

let prompt = library.prompt({
  ...openuiPromptOptions,
  // Examples and notes that use a component the prompt leaves out would only confuse.
  examples: (openuiPromptOptions.examples ?? []).filter((example) => !mentions(example)),
  additionalRules: (openuiPromptOptions.additionalRules ?? []).filter((rule) => !mentions(rule)),
  preamble,
  inlineMode: true,
  toolCalls: false,
  bindings: false,
});
// Group notes come from the full library: drop the ones about removed components, and the ones
// about $variables, Query() and @Filter/@Sort pipelines, which need bindings or tools.
prompt = prompt
  .split('\n')
  .filter((line) => !(line.startsWith('- ') && (mentions(line) || /realistic\/plausible/.test(line) || /\$[a-z]|Query\(|@Filter|@Sort|@Each/.test(line))))
  .join('\n');

writeFileSync(new URL('../src/lib/genui-prompt.txt', import.meta.url), prompt);
console.log(prompt.length, 'chars');
process.exit(0);
