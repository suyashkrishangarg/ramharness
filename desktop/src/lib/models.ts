// Models as people pick them: friendly names, provider names and the list each provider offers
// (`ramharness models --json`).

/** How the model answers, by the engine's setting names; an absent one is the model's own default. */
export type ModelSettings = Record<string, unknown>;

/** One setting a provider takes, as the engine describes it. */
export interface SettingSpec {
  name: string;
  label: string;
  help: string;
  kind: 'number' | 'whole' | 'choice' | 'switch' | 'texts';
  min?: number;
  max?: number;
  step?: number;
  choices?: string[];
}

export const EFFORTS: Record<string, { label: string; desc: string }> = {
  '': { label: 'Auto', desc: "The model's own default" },
  off: { label: 'Off', desc: 'Answers at once, without thinking first' },
  minimal: { label: 'Minimal', desc: 'Barely a think' },
  low: { label: 'Low', desc: 'A short think; quick and cheap' },
  medium: { label: 'Medium', desc: 'A balance of speed and care' },
  high: { label: 'High', desc: 'Thinks longer; better on hard problems' },
  xhigh: { label: 'Extra high', desc: 'Longer still, for the hardest work' },
  max: { label: 'Max', desc: 'The most the model can do; slowest' },
};

/** Until the list is read, or with an older engine: what every provider takes. */
const BASIC: SettingSpec[] = [
  { name: 'effort', label: 'Effort', help: 'How long it thinks before it answers', kind: 'choice', choices: ['off', 'low', 'medium', 'high', 'xhigh', 'max'] },
  { name: 'temperature', label: 'Temperature', help: 'Low is steady and exact, high is more varied', kind: 'number', min: 0, max: 2, step: 0.1 },
];

/** The settings `route` takes: its provider's, less those its own list leaves out. */
export function settingsFor(route: string, provider: ProviderInfo | undefined): SettingSpec[] {
  const model = provider?.models.find((m) => m.id === modelIdOf(route));
  const own = model?.settings;
  // Few models know "minimal", so it shows only where a model lists it.
  const levels = (c: string[] = []) => (model?.efforts?.length ? c.filter((x) => model.efforts!.includes(x)) : c.filter((x) => x !== 'minimal'));
  const all = (provider?.settings ?? BASIC).map((s) => (s.name === 'effort' ? { ...s, choices: levels(s.choices) } : s));
  return own ? all.filter((s) => own.includes(s.name)) : all;
}

/** `value` as typed: JSON where it is JSON, else text. */
export function typed(value: string): unknown {
  try {
    return JSON.parse(value);
  } catch {
    return value;
  }
}

/** `settings` with `patch` over it; null and '' unset a value. */
export function patched(settings: ModelSettings, patch: ModelSettings): ModelSettings {
  return Object.fromEntries(Object.entries({ ...settings, ...patch }).filter(([, v]) => v !== null && v !== '' && v !== undefined));
}

export interface ModelInfo {
  id: string;
  name?: string;
  context_window?: number;
  reasoning?: boolean;
  vision?: boolean;
  free?: boolean;
  /** When it came out, in Unix seconds, when the provider says. */
  created?: number;
  /** Names of the settings it takes, when the provider says. */
  settings?: string[];
  /** The effort levels it takes, when the provider says. */
  efforts?: string[];
}

export interface ProviderInfo {
  name: string;
  /** Set for one the user added: its name, address, key variable and the models they typed. */
  title?: string;
  base_url?: string;
  key_env?: string;
  added?: string[];
  configured: boolean;
  default_model?: string;
  error?: string;
  /** The ends of its keys that it does not accept; only when it was asked by name. */
  refused?: string[];
  models: ModelInfo[];
  settings?: SettingSpec[];
}

/** An account of `ramharness chatgpt --json`. */
export interface PlanAccount { id: string; email: string; signed_in: boolean; plan: boolean; active: boolean }

/** Where people see and limit what apps use of their ChatGPT plan. */
export const MANAGE_USAGE = 'https://chatgpt.com/settings/usage';

const PROVIDER_NAMES: Record<string, string> = {
  chatgpt: 'ChatGPT',
  nim: 'NVIDIA', gemini: 'Gemini', openai: 'OpenAI', openrouter: 'OpenRouter', ollama: 'Ollama',
  raminfer: 'raminfer', compatible: 'Compatible server',
};

/** Names of the providers the user added, kept up to date by the store. */
const added = new Map<string, string>();
export function nameProviders(list: ProviderInfo[]): void {
  added.clear();
  for (const p of list) if (p.title) added.set(p.name, p.title);
}

/** The provider part of a route ("nim:model" → "nim"). */
export function providerOf(route: string): string {
  return route.includes(':') ? route.slice(0, route.indexOf(':')) : route;
}

export function modelIdOf(route: string): string {
  return route.includes(':') ? route.slice(route.indexOf(':') + 1) : '';
}

export function providerName(route: string): string {
  const p = providerOf(route);
  return PROVIDER_NAMES[p] ?? added.get(p) ?? p;
}

const MAKERS: Record<string, string> = {
  nvidia: 'NVIDIA', 'z-ai': 'Z.ai', moonshotai: 'Moonshot AI', minimaxai: 'MiniMax', minimax: 'MiniMax', openai: 'OpenAI', 'x-ai': 'xAI',
  deepseek: 'DeepSeek', 'deepseek-ai': 'DeepSeek', 'stepfun-ai': 'StepFun', stepfun: 'StepFun', thinkingmachines: 'Thinking Machines',
  'meta-llama': 'Meta', mistralai: 'Mistral', bigcode: 'BigCode', 'perplexity-ai': 'Perplexity', openrouter: 'OpenRouter', 'ibm-granite': 'IBM',
};

/** Who made a model, when its id says so ("nim:qwen/qwen4" → "Qwen"). */
export function makerOf(route: string): string | undefined {
  const id = modelIdOf(route);
  const maker = id.includes('/') ? id.slice(0, id.indexOf('/')) : '';
  if (!maker) return undefined;
  return MAKERS[maker] ?? maker.split(/[-_]/).map((w) => w.charAt(0).toUpperCase() + w.slice(1)).join(' ');
}

/** Whether a model's id says it draws, speaks, steers robots or does another job than chat. */
export function otherJob(id: string): boolean {
  return /image|banana|(^|[-/])live(-|$)|robotics|^aqa$|genie|imagen|starcoder|calibration|computer-use/i.test(id);
}

const WORDS: Record<string, string> = {
  gpt: 'GPT', glm: 'GLM', vl: 'VL', ai: 'AI', oss: 'OSS', moe: 'MoE', deepseek: 'DeepSeek', minimax: 'MiniMax',
  it: '', instruct: '', chat: '', latest: '', xs: 'XS',
};

/** "nim:nvidia/nemotron-3.5-super-vl-120b-a12b" → "Nemotron 3.5 Super VL 120B". */
export function modelName(route: string): string {
  if (!route) return 'Choose a model';
  const id = modelIdOf(route) || route;
  if (!id) return providerName(route);
  if (providerOf(route) === 'raminfer' && id === 'local') return 'Local model';
  if (id === 'openrouter/auto') return 'Auto';
  const [base, tag] = id.slice(id.lastIndexOf('/') + 1).split(':');
  const words = base
    .split(/[-_\s]+/)
    .filter((w) => !/^a\d+b$/i.test(w))
    .map((w) => {
      const key = w.toLowerCase();
      if (key in WORDS) return WORDS[key];
      if (/^e?\d+(\.\d+)?[bkm]$/i.test(w)) return w.toUpperCase();
      return w.charAt(0).toUpperCase() + w.slice(1);
    })
    .filter(Boolean);
  let name = words.join(' ').replace(/^GPT (\d)/, 'GPT-$1');
  if (tag && tag !== 'latest') name += tag === 'free' ? ' (free)' : ` ${/^\d/.test(tag) ? tag.toUpperCase() : tag}`;
  return name || id;
}

/** Models matching every word of `query`, by id or friendly name. */
export function matches(route: string, info: ModelInfo | undefined, query: string): boolean {
  const hay = `${route} ${modelName(route)} ${info?.name ?? ''} ${providerName(route)}`.toLowerCase();
  return query.toLowerCase().split(/\s+/).every((w) => hay.includes(w));
}

/** Newest first; without dates, the biggest and the latest by name. Names that leave the size out
 * are mostly the large ones. */
export function byInterest(a: ModelInfo, b: ModelInfo): number {
  if (a.created || b.created) return (b.created ?? 0) - (a.created ?? 0) || a.id.localeCompare(b.id);
  const size = (m: ModelInfo) => Number(/(?:^|[-_:])e?(\d+(?:\.\d+)?)b(?![a-z0-9])/i.exec(m.id)?.[1] ?? Infinity);
  const [x, y] = [size(a), size(b)];
  return x === y ? b.id.localeCompare(a.id, undefined, { numeric: true }) : y - x;
}

/** The effort in a word, for the model button; empty: the model's own. */
export function effortLabel(settings: ModelSettings): string {
  const effort = String(settings.effort ?? '');
  return !effort ? '' : effort === 'off' ? 'No thinking' : (EFFORTS[effort]?.label ?? effort);
}

/** How `route` answers when it is picked: as it was left, else with the effort of the model before
 * it when it takes that. Other settings suit one model, so they stay behind. */
export function settingsOn(route: string, tuning: Record<string, ModelSettings>, before: ModelSettings, levels: string[] | undefined): ModelSettings {
  if (tuning[route]) return tuning[route];
  return before.effort && levels?.includes(String(before.effort)) ? { effort: before.effort } : {};
}

/** The models the short menu shows: the starred ones, then the last used, up to `most`. The current
 * one is always among them, and picking one does not move the starred ones. */
export function shortList(current: string, starred: string[], recent: string[], usable: (route: string) => boolean, most: number): string[] {
  const all = [...new Set([...starred, ...recent])].filter((r) => r === current || usable(r));
  const top = all.slice(0, most);
  return !current || top.includes(current) ? top : [current, ...top.slice(0, most - 1)];
}

/** Merges a fresh list over the last one. A provider that could not be asked keeps its models, and
 * `since` gets the time each model first showed up (0 for a provider's first list). */
export function merged(
  before: { providers: ProviderInfo[]; since: Record<string, number> },
  fresh: ProviderInfo[],
  now: number,
): { providers: ProviderInfo[]; since: Record<string, number> } {
  const since: Record<string, number> = {};
  const providers = fresh.map((p) => {
    const old = before.providers.find((o) => o.name === p.name)?.models ?? [];
    const models = p.models.length || !p.configured || !p.error ? p.models : old;
    for (const m of models) {
      const route = `${p.name}:${m.id}`;
      since[route] = before.since[route] ?? (old.length ? now : 0);
    }
    return { ...p, models };
  });
  return { providers, since };
}
