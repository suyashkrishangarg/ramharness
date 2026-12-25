// What the settings search looks through. `find.test.ts` checks that every title is on its page.

import type { SettingsPage } from '../lib/store';

interface Found { page: SettingsPage; where: string; title: string }

/** Each page's rows and sections; after the bar, other words people type for them. */
export const INDEX: { page: SettingsPage; where: string; file: string; titles: string[] }[] = [
  {
    page: 'general', where: 'General', file: 'General',
    titles: [
      'Theme|dark light appearance colour color', 'Text size|font zoom bigger', 'Code font|monospace terminal', 'Code colours|theme syntax highlight colors', 'Conversation width|transcript', 'Reduce motion|animation',
      'Send with|enter key', 'Charts and forms in replies|generative ui', 'Steps in a chat|tool details thinking verbose', 'Show time and tokens|cost',
      'When it finishes|notification alert', 'When it needs you|notification alert approval', 'Name chats for me|title rename', 'Archive old chats|tidy clean delete', 'Start with the computer|login sign in autostart boot', 'Keep the computer awake|sleep', 'Keep running in the tray|background close', 'Quick question|shortcut hotkey',
      'Restore default settings|reset',
    ],
  },
  {
    page: 'models', where: 'Models', file: 'Models',
    titles: ['Model for new chats|default effort temperature thinking top p seed', 'Backup model|fallback rate limit second', 'Agent profile|tools minimal', 'Context window|tokens compact', 'Output style|reply tone', 'Your models|starred favorite'],
  },
  { page: 'keys', where: 'Providers', file: 'Providers', titles: ['Your own|custom provider server address', 'Ready to use|built in api key openai nvidia gemini openrouter ollama', 'Web search|api key tinyfish jina tavily exa firecrawl internet'] },
  { page: 'keys', where: 'Providers', file: 'ChatGpt', titles: ['Your ChatGPT plan|sign in account subscription openai'] },
  {
    page: 'permissions', where: 'Permissions', file: 'Permissions',
    titles: [
      'Trusted folders', 'Mode|full access sandbox approval ask', 'Plan first', 'Internet|web network', 'Browser|sites shopping sign in chrome edge', 'Computer use|mouse screen', 'Images for every model|vision',
      'Undo for file changes|checkpoints rewind restore', 'Tool rules for this app|always never allow deny block tools',
    ],
  },
  { page: 'memory', where: 'Memory', file: 'Memory', titles: ['Let the agent keep notes|remember', 'For every chat|instructions personal system prompt agents.md'] },
  { page: 'usage', where: 'Usage', file: 'Usage', titles: ['Usage|tokens limit cost'] },
  { page: 'connectors', where: 'Plugins', file: 'Connectors', titles: ['Your connectors|mcp servers tools', 'Directory|mcp add'] },
  { page: 'plugins', where: 'Plugins', file: 'Plugins', titles: ['Plugins|marketplace extensions', 'Your plugins'] },
  { page: 'skills', where: 'Plugins', file: 'Addons', titles: ['Skills'] },
  { page: 'commands', where: 'Plugins', file: 'Addons', titles: ['Commands|slash'] },
  { page: 'agents', where: 'Plugins', file: 'Addons', titles: ['Subagents|agents'] },
  { page: 'hooks', where: 'Plugins', file: 'Addons', titles: ['Hooks'] },
  {
    page: 'engine', where: 'Engine', file: 'Engine',
    titles: ['ramharness executable|path location', 'Restart engines', 'Step budget|max steps limit', 'Agent teams', 'Extra variables for the engine|environment proxy', 'Check|doctor diagnostics sandbox shell health'],
  },
  { page: 'shortcuts', where: 'Keyboard', file: 'About', titles: ['Keyboard|shortcuts keys hotkeys', 'Yours to change|shortcuts rebind'] },
  { page: 'about', where: 'About', file: 'About', titles: ['Updates|version', 'Chats are stored in|folder data', 'Open source|licence license'] },
];

/** Settings with every word of `query`; those with it in their name come first. */
export function findSettings(query: string): Found[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  return INDEX.flatMap(({ page, where, titles }) => titles.map((t) => ({ page, where, title: t.split('|')[0], all: `${t} ${where}`.toLowerCase() })))
    .filter((r) => words.every((w) => r.all.includes(w)))
    .sort((a, b) => Number(b.title.toLowerCase().includes(words[0])) - Number(a.title.toLowerCase().includes(words[0])))
    .map(({ page, where, title }) => ({ page, where, title }));
}
