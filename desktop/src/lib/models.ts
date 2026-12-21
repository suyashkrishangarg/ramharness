// Models as people pick them: friendly names, provider names and the list each provider offers
// (`ramharness models --json`).

export type Effort = '' | 'off' | 'low' | 'medium' | 'high' | 'max';

export const EFFORTS: { id: Effort; label: string; desc: string }[] = [
  { id: '', label: 'Auto', desc: "The model's own default" },
  { id: 'off', label: 'Off', desc: 'Answers at once, without thinking first' },
  { id: 'low', label: 'Low', desc: 'A short think; quick and cheap' },
  { id: 'medium', label: 'Medium', desc: 'A balance of speed and care' },
  { id: 'high', label: 'High', desc: 'Thinks longer; better on hard problems' },
  { id: 'max', label: 'Max', desc: 'The most the provider offers; slowest' },
];

export interface ModelInfo {
  id: string;
  name?: string;
  context_window?: number;
  reasoning?: boolean;
  vision?: boolean;
  free?: boolean;
}

export interface ProviderInfo {
  name: string;
  configured: boolean;
  default_model?: string;
  error?: string;
  models: ModelInfo[];
}

const PROVIDER_NAMES: Record<string, string> = {
  nim: 'NVIDIA', gemini: 'Gemini', openai: 'OpenAI', openrouter: 'OpenRouter', ollama: 'Ollama',
  raminfer: 'raminfer', compatible: 'Compatible server', echo: 'Offline test',
};

/** The provider part of a route ("nim:model" → "nim"; "echo" → "echo"). */
export function providerOf(route: string): string {
  return route.includes(':') ? route.slice(0, route.indexOf(':')) : route;
}

export function modelIdOf(route: string): string {
  return route.includes(':') ? route.slice(route.indexOf(':') + 1) : '';
}

export function providerName(route: string): string {
  const p = providerOf(route);
  return PROVIDER_NAMES[p] ?? p;
}

const WORDS: Record<string, string> = {
  gpt: 'GPT', glm: 'GLM', vl: 'VL', ai: 'AI', oss: 'OSS', moe: 'MoE', deepseek: 'DeepSeek', minimax: 'MiniMax',
  it: '', instruct: '', chat: '', latest: '', xs: 'XS',
};

/** "nim:nvidia/nemotron-3.5-super-vl-120b-a12b" → "Nemotron 3.5 Super VL 120B". */
export function modelName(route: string): string {
  if (route === 'echo') return 'Echo (no model)';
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

export function settingsLabel(effort: Effort, temperature: number | null): string {
  const parts: string[] = [];
  if (effort) parts.push(effort === 'off' ? 'No thinking' : EFFORTS.find((e) => e.id === effort)!.label);
  if (temperature !== null) parts.push(`${temperature}°`);
  return parts.join(' · ');
}
