// App preferences, kept in the webview's local storage. Engine settings that
// the CLI also reads (permissions, routing, MCP) live in the engine's own
// files and are edited there, so the terminal and the app agree.

import { type ModelSettings, patched } from './models';
import type { Overrides } from './shortcuts';

export type Theme = 'system' | 'light' | 'dark';
export type PermissionMode = 'default' | 'read-only' | 'workspace-write' | 'danger-full-access';

export interface AppSettings {
  theme: Theme;
  fontSize: number;
  /** A font installed here, for code and the terminal. Empty: the app's own. */
  codeFont: string;
  /** Colours of highlighted code. */
  codeTheme: 'moss' | 'classic' | 'plain';
  chatWidth: 'narrow' | 'normal' | 'wide';
  sendKey: 'enter' | 'ctrl-enter';
  /** How much of the work a chat shows. */
  steps: 'summary' | 'list' | 'details';
  showTurnStats: boolean;
  /** Notifications while the app is in the background. */
  notifyOnDone: boolean;
  notifyOnAsk: boolean;
  /** Ask the model for a short name for a new chat. */
  nameChats: boolean;
  /** Days without a message after which a chat goes to the archive; 0: never. */
  archiveAfter: number;
  reduceMotion: boolean;
  /** Closing the window leaves the app in the tray, so scheduled tasks still run. */
  stayInTray: boolean;
  keepAwake: boolean;
  /** Keys that open the quick question box from anywhere; empty: off. */
  quickKeys: string;
  /** Keys the user changed, by action. */
  shortcuts: Overrides;

  enginePath: string;
  /** Route `provider:model` new chats use; empty = the engine's routing default. */
  defaultModel: string;
  /** Route that answers when the chat's model fails or is at its limit; empty: none. */
  backupModel: string;
  /** The model picked last in a chat: new chats start with it. */
  lastModel: string;
  favoriteModels: string[];
  /** The last models picked, newest first. */
  recentModels: string[];
  /** How each model answers (effort, temperature and the rest), by route; absent: its own way. */
  tuning: Record<string, ModelSettings>;
  permissionMode: PermissionMode;
  planByDefault: boolean;
  allowNetwork: boolean;
  computerUse: boolean;
  browser: boolean;
  vision: boolean;
  checkpoints: boolean;
  profile: 'standard' | 'minimal' | 'chat';
  contextWindow: string;
  maxSteps: string;
  outputStyle: string;
  appendSystemPrompt: string;
  allowedTools: string;
  disallowedTools: string;
  agentTeams: boolean;
  autoMemory: boolean;
  /** Let the agent answer with interactive UI (OpenUI) where it helps. */
  generativeUi: boolean;
  /** Extra environment for the engine: base URLs and the like (not keys). */
  env: Record<string, string>;
}

export const DEFAULT_MODELS = [
  'gemini:gemini-3.5-flash-lite',
  'nim:nvidia/nemotron-3.5-super-vl-120b-a12b',
  'openai:gpt-5.5',
  'openrouter:openrouter/auto',
  'ollama:qwen3.5:4b',
  'raminfer:local',
];

export const DEFAULTS: AppSettings = {
  theme: 'system',
  fontSize: 15,
  codeFont: '',
  codeTheme: 'moss',
  chatWidth: 'normal',
  sendKey: 'enter',
  steps: 'summary',
  showTurnStats: true,
  notifyOnDone: true,
  notifyOnAsk: true,
  nameChats: true,
  archiveAfter: 0,
  reduceMotion: false,
  stayInTray: false,
  keepAwake: false,
  quickKeys: 'Ctrl+Alt+Space',
  shortcuts: {},
  enginePath: '',
  defaultModel: '',
  backupModel: '',
  lastModel: '',
  favoriteModels: DEFAULT_MODELS,
  recentModels: [],
  tuning: {},
  permissionMode: 'workspace-write',
  planByDefault: false,
  allowNetwork: false,
  computerUse: false,
  browser: true,
  vision: false,
  checkpoints: true,
  profile: 'standard',
  contextWindow: '',
  maxSteps: '',
  outputStyle: '',
  appendSystemPrompt: '',
  allowedTools: '',
  disallowedTools: '',
  agentTeams: false,
  autoMemory: true,
  generativeUi: true,
  env: {},
};

const KEY = 'ramharness.settings.v1';

export function loadSettings(): AppSettings {
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) {
      const { modelSettings, expandTools, ...saved } = JSON.parse(raw) as Partial<AppSettings> & { modelSettings?: ModelSettings; expandTools?: boolean };
      const kept = { ...DEFAULTS, ...saved };
      // Before 0.4.3 one set of settings went with every model, and steps were open or shut.
      const last = kept.lastModel || kept.defaultModel;
      if (!saved.tuning && last && modelSettings && Object.keys(modelSettings).length)
        // What was set for an open model means nothing to a ChatGPT plan.
        kept.tuning = { [last]: last.startsWith('chatgpt:') ? patched({}, { effort: modelSettings.effort }) : modelSettings };
      if (saved.notifyOnAsk === undefined) kept.notifyOnAsk = kept.notifyOnDone;
      if (!saved.steps && expandTools) kept.steps = 'details';
      // Versions before 0.4 offered an offline test provider as a model.
      const real = (route: string) => route !== 'echo';
      return { ...kept, favoriteModels: kept.favoriteModels.filter(real), defaultModel: real(kept.defaultModel) ? kept.defaultModel : '', lastModel: real(kept.lastModel) ? kept.lastModel : '' };
    }
  } catch {
    /* fall through */
  }
  return { ...DEFAULTS };
}

export function saveSettings(s: AppSettings): void {
  localStorage.setItem(KEY, JSON.stringify(s));
}

/** Settings that change the engine's command line; a change restarts idle engines. */
export function engineSignature(s: AppSettings): string {
  return JSON.stringify([
    s.enginePath, s.permissionMode, s.allowNetwork, s.computerUse, s.browser, s.vision, s.checkpoints, s.profile,
    s.contextWindow, s.maxSteps, s.outputStyle, s.appendSystemPrompt, s.allowedTools, s.disallowedTools,
    s.agentTeams, s.autoMemory, s.env, s.generativeUi, s.backupModel,
  ]);
}

export function splitRoute(route: string): { provider: string; model: string } {
  const i = route.indexOf(':');
  return i < 0 ? { provider: route, model: '' } : { provider: route.slice(0, i), model: route.slice(i + 1) };
}

export function serveArgs(s: AppSettings): string[] {
  const args: string[] = [];
  if (s.defaultModel) {
    const { provider, model } = splitRoute(s.defaultModel);
    if (provider) args.push('--provider', provider);
    if (model) args.push('--model', model);
  }
  if (s.backupModel) args.push('--fallback', s.backupModel);
  if (s.permissionMode !== 'default') args.push('--permission-mode', s.permissionMode);
  // The mode above is where a chat starts, not the most it may have.
  args.push('--any-permission-mode');
  if (s.allowNetwork) args.push('--allow-network');
  if (s.computerUse) args.push('--computer-use');
  if (s.vision) args.push('--vision');
  if (!s.checkpoints) args.push('--no-checkpoints');
  if (s.profile !== 'standard') args.push('--profile', s.profile);
  if (s.contextWindow.trim()) args.push('--context-window', s.contextWindow.trim());
  if (s.maxSteps.trim()) args.push('--max-steps', s.maxSteps.trim());
  if (s.outputStyle.trim()) args.push('--output-style', s.outputStyle.trim());
  if (s.appendSystemPrompt.trim()) args.push('--append-system-prompt', s.appendSystemPrompt.trim());
  if (s.allowedTools.trim()) args.push('--allowed-tools', s.allowedTools.trim());
  if (s.disallowedTools.trim()) args.push('--disallowed-tools', s.disallowedTools.trim());
  return args;
}

export function engineEnv(s: AppSettings): Record<string, string> {
  // A request stays on screen until it is answered; the engine's own limit is two minutes.
  const env: Record<string, string> = { RAMHARNESS_APPROVAL_TIMEOUT_SECS: '86400', ...s.env };
  if (s.agentTeams) env.RAMHARNESS_AGENT_TEAMS = '1';
  if (!s.browser) env.RAMHARNESS_BROWSER = 'off';
  if (!s.autoMemory) env.RAMHARNESS_AUTO_MEMORY = '0';
  return env;
}
