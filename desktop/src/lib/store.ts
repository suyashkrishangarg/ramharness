// App state: projects, chats, engines and the UI around them. Components read it
// through `useStore()` and call its methods; every change bumps `version`.

import { useSyncExternalStore } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { isPermissionGranted, requestPermission, sendNotification } from '@tauri-apps/plugin-notification';
import { baseName, joinPath, native, type FileEntry } from './bridge';
import { Engine, RpcError } from './engine';
import {
  type AppSettings,
  type PermissionMode,
  engineEnv,
  engineSignature,
  loadSettings,
  saveSettings,
  serveArgs,
  splitRoute,
} from './settings';
import { type EngineEvent, Transcript } from './transcript';
import { artifactBlocks } from './genui';
import { GENUI_PLUGIN, GENUI_STUB } from './genui-skill';
import { ARTIFACTS_PROMPT, type Artifact, type ArtifactKind, collect } from './artifacts';
import { type Schedule, nextRun } from './schedules';
import { splitFiles } from './attach';
import { Updater } from './updater';
import { type Effort, type ProviderInfo, modelIdOf, modelName, providerOf } from './models';

export interface Project {
  path: string;
  name: string;
  /** The user's trust decision: true lets the agent run commands here;
   * false is "not now"; absent means not asked yet. */
  trusted?: boolean;
}

export interface SessionRow {
  session_id: string;
  status: string;
  event_count: number;
  started_at_ms: number;
  updated_at_ms: number;
  session_dir: string;
}

export interface SessionMeta {
  title?: string;
  project?: string;
  pinned?: boolean;
  deleted?: boolean;
  /** The chat's model settings, kept for when it is opened again. */
  effort?: Effort;
  temperature?: number | null;
  renamed?: boolean;
  /** Started by a scheduled task. */
  scheduled?: boolean;
}

export interface Approval {
  id: number;
  tool: string;
  summary: string;
  timeoutSecs?: number;
  at: number;
}

export interface QuestionOption {
  label: string;
  description?: string;
}
export interface Question {
  id: number;
  questions: { question: string; header?: string; options: QuestionOption[]; multiSelect?: boolean }[];
}

export interface Attachment {
  name: string;
  dataUrl: string;
}

export class Chat {
  sessionId: string | null = null;
  transcript = new Transcript();
  live = false;
  busy = false;
  loading = false;
  approvals: Approval[] = [];
  /** Tools the user allowed for the rest of this chat. */
  allowed = new Set<string>();
  questions: Question[] = [];
  queue: { text: string; images: Attachment[] }[] = [];
  optimistic: { text: string; images: Attachment[] } | null = null;
  model: string;
  effort: Effort;
  /** null: the model's own default. */
  temperature: number | null;
  plan: boolean;
  mode: PermissionMode;
  draft = '';
  /** Set for a chat a scheduled task started: the task's name. */
  scheduled?: string;
  onStarted?: (sessionId: string) => void;
  constructor(
    readonly key: string,
    public project: string,
    s: AppSettings,
  ) {
    this.model = s.defaultModel;
    this.effort = s.effort;
    this.temperature = s.temperature;
    this.plan = s.planByDefault;
    this.mode = s.permissionMode;
  }
}

/** What the middle of the window shows. */
export type View = 'chat' | 'library' | 'scheduled';

/** One artifact in the library: enough to list it and open its chat. */
export interface LibraryEntry {
  id: string;
  title: string;
  kind: ArtifactKind;
  sessionId: string;
  at: number;
}

export type RightPanel = null | 'artifacts' | 'changes' | 'files' | 'tasks' | 'info';
export type SettingsPage =
  | 'general'
  | 'models'
  | 'keys'
  | 'permissions'
  | 'connectors'
  | 'skills'
  | 'plugins'
  | 'hooks'
  | 'agents'
  | 'commands'
  | 'memory'
  | 'engine'
  | 'shortcuts'
  | 'about';

export interface Toast {
  id: number;
  text: string;
  tone: 'info' | 'error' | 'ok';
}

/** The key each cloud provider reads; local providers need none. */
export const PROVIDER_KEYS: Record<string, string> = {
  gemini: 'GEMINI_API_KEY',
  nim: 'NVIDIA_API_KEY',
  openai: 'OPENAI_API_KEY',
  openrouter: 'OPENROUTER_API_KEY',
  compatible: 'RAMHARNESS_COMPATIBLE_API_KEY',
};
const LOCAL_PROVIDERS = new Set(['raminfer', 'ollama', 'echo']);
export type Readiness = 'key' | 'local' | 'missing' | 'unknown';

export { providerOf };

const PROJECTS_KEY = 'ramharness.projects.v1';
const META_KEY = 'ramharness.meta.v1';
const UI_KEY = 'ramharness.ui.v1';
const CATALOG_KEY = 'ramharness.models.v1';
const LIBRARY_KEY = 'ramharness.artifacts.v1';
const SCHEDULES_KEY = 'ramharness.schedules.v1';
const LIBRARY_MAX = 500;

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

let chatCounter = 0;

export class Store {
  version = 0;
  settings: AppSettings = loadSettings();
  projects: Project[] = readJson<Project[]>(PROJECTS_KEY, []);
  activeProject: string | null = readJson<{ project?: string }>(UI_KEY, {}).project ?? null;
  meta: Record<string, SessionMeta> = readJson(META_KEY, {});
  sessions: SessionRow[] = [];
  chats = new Map<string, Chat>();
  activeChat: string | null = null;
  home = '';
  exe: string | null = null;
  sessionRoot = '';
  engines = new Map<string, Engine>();
  engineStarting = new Map<string, Promise<Engine>>();
  engineError: string | null = null;
  files = new Map<string, FileEntry[]>();
  sidebar = readJson<{ sidebar?: boolean }>(UI_KEY, {}).sidebar ?? true;
  /** Width of the panel beside the chat, in pixels. */
  rightWidth = readJson<{ right?: number }>(UI_KEY, {}).right ?? 460;
  view: View = 'chat';
  /** The resolved theme, set before anything renders with it. */
  dark = applyTheme(this.settings.theme);
  artifactId: string | null = null;
  library: LibraryEntry[] = readJson<LibraryEntry[]>(LIBRARY_KEY, []);
  schedules: Schedule[] = readJson<Schedule[]>(SCHEDULES_KEY, []);
  rightPanel: RightPanel = null;
  lastPanel: Exclude<RightPanel, null> = 'files';
  settingsPage: SettingsPage | null = null;
  /** Which cloud keys are saved or in the environment, by key name. */
  keys: Record<string, boolean> = {};
  /** The routing file's default route, used when no model is chosen. */
  engineDefault = 'echo';
  paletteOpen = false;
  searchQuery = '';
  toasts: Toast[] = [];
  ready = false;
  /** Desktop updates: a quiet check after start, a manual one in About. */
  updater = new Updater(() => this.emit());
  private listeners = new Set<() => void>();
  private signature = engineSignature(this.settings);
  private titling = new Set<string>();

  // ---- subscription ---------------------------------------------------------
  subscribe = (fn: () => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };
  private frame = 0;
  emit(): void {
    this.version++;
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      for (const l of this.listeners) l();
    });
  }
  private persistUi(): void {
    localStorage.setItem(UI_KEY, JSON.stringify({ project: this.activeProject, sidebar: this.sidebar, right: this.rightWidth }));
  }
  private persistMeta(): void {
    localStorage.setItem(META_KEY, JSON.stringify(this.meta));
  }

  toast(text: string, tone: Toast['tone'] = 'info'): void {
    const id = Date.now() + Math.random();
    this.toasts = [...this.toasts, { id, text, tone }];
    this.emit();
    setTimeout(() => {
      this.toasts = this.toasts.filter((t) => t.id !== id);
      this.emit();
    }, tone === 'error' ? 7000 : 3500);
  }

  // ---- start up -------------------------------------------------------------
  async init(): Promise<void> {
    this.home = (await native.homeDir()) ?? '';
    this.sessionRoot = this.home ? joinPath(this.home, '.ramharness', 'ram-events') : '';
    await this.locateEngine();
    await this.refreshKeys();
    await this.chooseFirstDefault();
    const launched = await native.launchFolder().catch(() => null);
    if (launched) {
      if (!this.projects.some((p) => p.path === launched)) {
        this.projects = [...this.projects, { path: launched, name: baseName(launched) }];
        localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
      }
      this.activeProject = launched;
    }
    if (this.activeProject && !this.projects.some((p) => p.path === this.activeProject)) this.activeProject = null;
    if (!this.activeProject && this.projects.length) this.activeProject = this.projects[0].path;
    this.ready = true;
    this.emit();
    // Only inside the app: a browser preview has no updater.
    if ('__TAURI_INTERNALS__' in window) setTimeout(() => void this.updater.check(false), 8000);
    await this.refreshSessions();
    if (this.activeProject) {
      void this.ensureEngine(this.activeProject).catch(() => undefined);
      void this.loadFiles(this.activeProject);
    }
    this.newChat();
    window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => this.applyTheme());
    this.runDueSchedules();
    setInterval(() => this.runDueSchedules(), 20_000);
  }

  private applyTheme(): void {
    this.dark = applyTheme(this.settings.theme);
    this.emit();
  }

  toggleTheme(): void {
    this.update({ theme: this.dark ? 'light' : 'dark' });
  }

  // ---- views ----------------------------------------------------------------
  setView(view: View): void {
    this.view = view;
    this.emit();
  }

  // ---- artifacts ------------------------------------------------------------
  private artifactCache = new WeakMap<Chat, { key: string; list: Artifact[] }>();

  /** The chat's artifacts, oldest first. */
  artifacts(chat: Chat): Artifact[] {
    const items = chat.transcript.items;
    const last = items[items.length - 1];
    const key = `${items.length}/${chat.transcript.lastSeq}/${last?.kind === 'assistant' ? last.text.length : ''}/${chat.busy}`;
    const known = this.artifactCache.get(chat);
    if (known?.key === key) return known.list;
    const list = collect(items, artifactBlocks);
    this.artifactCache.set(chat, { key, list });
    return list;
  }

  showArtifact(chat: Chat, id: string): void {
    this.activeChat = chat.key;
    this.artifactId = id;
    this.showPanel('artifacts');
  }

  private keepArtifacts(chat: Chat): void {
    if (!chat.sessionId) return;
    const sessionId = chat.sessionId;
    const known = new Map(this.library.map((e) => [`${e.sessionId}/${e.id}`, e]));
    let changed = false;
    for (const a of this.artifacts(chat)) {
      const key = `${sessionId}/${a.id}`;
      if (known.get(key)?.title === a.title) continue;
      known.set(key, { id: a.id, title: a.title, kind: a.kind, sessionId, at: known.get(key)?.at ?? Date.now() });
      changed = true;
    }
    if (changed) this.saveLibrary([...known.values()].sort((a, b) => b.at - a.at).slice(0, LIBRARY_MAX));
  }

  private saveLibrary(list: LibraryEntry[]): void {
    this.library = list;
    localStorage.setItem(LIBRARY_KEY, JSON.stringify(list));
    this.emit();
  }

  forgetArtifact(e: LibraryEntry): void {
    this.saveLibrary(this.library.filter((x) => x !== e));
  }

  async openArtifact(e: LibraryEntry): Promise<void> {
    await this.openSession(e.sessionId);
    const chat = this.chatBySession(e.sessionId);
    if (chat) this.showArtifact(chat, e.id);
  }

  // ---- scheduled tasks ------------------------------------------------------
  private saveSchedules(list: Schedule[]): void {
    this.schedules = list;
    localStorage.setItem(SCHEDULES_KEY, JSON.stringify(list));
    this.emit();
  }

  saveSchedule(s: Schedule): void {
    const known = this.schedules.some((x) => x.id === s.id);
    this.saveSchedules(known ? this.schedules.map((x) => (x.id === s.id ? s : x)) : [...this.schedules, s]);
  }

  removeSchedule(id: string): void {
    this.saveSchedules(this.schedules.filter((s) => s.id !== id));
  }

  private runDueSchedules(): void {
    const now = Date.now();
    for (const s of this.schedules) {
      if (!s.enabled || !s.nextAt || s.nextAt > now) continue;
      // Moved on first, so a slow start cannot run it twice.
      this.saveSchedule({ ...s, nextAt: nextRun(s, now) });
      void this.runSchedule(s);
    }
  }

  /** Runs a task in a new chat, without leaving the one on screen. */
  async runSchedule(task: Schedule): Promise<void> {
    if (!this.projects.some((p) => p.path === task.project)) {
      this.toast(`"${task.name}" did not run: its project is no longer in the list.`, 'error');
      return;
    }
    const key = `new-${++chatCounter}`;
    const chat = new Chat(key, task.project, this.settings);
    if (task.model) chat.model = task.model;
    chat.mode = task.mode;
    chat.plan = false;
    chat.scheduled = task.name;
    this.chats.set(key, chat);
    this.toast(`Started "${task.name}".`);
    chat.onStarted = (sessionId) => {
      this.setMeta(sessionId, { title: task.name, scheduled: true });
      const now = this.schedules.find((x) => x.id === task.id);
      if (now) this.saveSchedule({ ...now, runs: [{ at: Date.now(), sessionId }, ...now.runs].slice(0, 20) });
    };
    await this.send(chat, task.prompt);
  }

  async refreshKeys(): Promise<void> {
    const names = Object.values(PROVIDER_KEYS);
    const [stored, env] = await Promise.all([
      native.secretStatus().catch(() => ({}) as Record<string, boolean>),
      native.envPresent(names).catch(() => ({}) as Record<string, boolean>),
    ]);
    this.keys = Object.fromEntries(names.map((n) => [n, !!stored[n] || !!env[n]]));
    if (this.home) {
      const text = await native.readText(joinPath(this.home, '.ramharness', 'routing.json')).catch(() => null);
      try {
        const route = text ? (JSON.parse(text) as { default?: unknown }).default : undefined;
        this.engineDefault = typeof route === 'string' && route ? route : 'echo';
      } catch {
        this.engineDefault = 'echo';
      }
    }
    this.emit();
  }

  /** What each provider offers, from `ramharness models`; kept a day. */
  catalog: ProviderInfo[] = readJson<{ providers?: ProviderInfo[] }>(CATALOG_KEY, {}).providers ?? [];
  catalogLoading = false;
  private catalogAt = readJson<{ at?: number }>(CATALOG_KEY, {}).at ?? 0;

  async loadCatalog(force = false): Promise<void> {
    if (this.catalogLoading || (!force && this.catalog.length && Date.now() - this.catalogAt < 86_400_000)) return;
    this.catalogLoading = true;
    this.emit();
    try {
      const out = await this.cli(['models', '--json']);
      if (out.code !== 0) throw new Error(out.stderr.trim() || 'the engine could not list models');
      this.catalog = (JSON.parse(out.stdout) as { providers: ProviderInfo[] }).providers;
      this.catalogAt = Date.now();
      localStorage.setItem(CATALOG_KEY, JSON.stringify({ providers: this.catalog, at: this.catalogAt }));
    } catch (e) {
      if (force) this.toast(`Could not list models: ${(e as Error).message}`, 'error');
    } finally {
      this.catalogLoading = false;
      this.emit();
    }
  }

  modelInfo(route: string) {
    const id = modelIdOf(route);
    return this.catalog.find((p) => p.name === providerOf(route))?.models.find((m) => m.id === id);
  }

  /** Where the engine starts to clear older output: the setting, or 128k, or less when the
   * model takes less. */
  contextWindow(route: string): number {
    return Number(this.settings.contextWindow) || Math.min(this.modelInfo(route)?.context_window ?? 128_000, 128_000);
  }

  toggleFavorite(route: string): void {
    const list = this.settings.favoriteModels;
    this.update({ favoriteModels: list.includes(route) ? list.filter((m) => m !== route) : [...list, route] });
  }

  readiness(route: string): Readiness {
    const provider = providerOf(route || this.engineDefault);
    if (LOCAL_PROVIDERS.has(provider)) return 'local';
    const key = PROVIDER_KEYS[provider];
    if (!key) return 'unknown';
    return this.keys[key] ? 'key' : 'missing';
  }

  /** The route a new chat uses. */
  get defaultRoute(): string {
    return this.settings.defaultModel || this.engineDefault;
  }

  /** On a fresh install the engine's default is the offline echo provider:
   * start with the first favorite that has a key instead. */
  private async chooseFirstDefault(): Promise<void> {
    if (this.settings.defaultModel || providerOf(this.engineDefault) !== 'echo') return;
    const ready = this.settings.favoriteModels.find((m) => this.readiness(m) === 'key');
    if (ready) this.update({ defaultModel: ready });
  }

  async locateEngine(): Promise<void> {
    this.exe = await native.resolveEngine(this.settings.enginePath || undefined);
    this.emit();
  }

  // ---- settings -------------------------------------------------------------
  update(patch: Partial<AppSettings>): void {
    this.settings = { ...this.settings, ...patch };
    saveSettings(this.settings);
    if ('theme' in patch) this.dark = applyTheme(this.settings.theme);
    const sig = engineSignature(this.settings);
    if (sig !== this.signature) {
      this.signature = sig;
      if ('enginePath' in patch) void this.locateEngine();
      void this.restartIdleEngines();
    }
    this.emit();
  }

  /** Whether any chat has a turn running. */
  anyBusy(): boolean {
    return [...this.chats.values()].some((c) => c.busy);
  }

  /** Installs a downloaded update and restarts, unless a turn is running. */
  async restartToUpdate(): Promise<void> {
    if (this.anyBusy()) {
      this.toast('A turn is running. Restart when it finishes.');
      return;
    }
    await this.updater.restart(false);
  }

  /** Restarts engines with no running turn so new settings apply. */
  async restartIdleEngines(): Promise<void> {
    for (const [path, engine] of this.engines) {
      const busy = [...this.chats.values()].some((c) => c.project === path && c.busy);
      if (busy) continue;
      this.engines.delete(path);
      for (const c of this.chats.values()) if (c.project === path) c.live = false;
      await engine.stop();
    }
    this.emit();
  }

  // ---- projects -------------------------------------------------------------
  addProject(path: string): void {
    if (!this.projects.some((p) => p.path === path)) {
      this.projects = [...this.projects, { path, name: baseName(path) }];
      localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
    }
    this.selectProject(path);
  }

  isTrusted(path: string | null): boolean {
    return !!path && this.projects.some((p) => p.path === path && p.trusted === true);
  }

  /** Records the trust decision and restarts the folder's engine with it. */
  async setTrust(path: string, trusted: boolean): Promise<void> {
    const before = this.isTrusted(path);
    this.projects = this.projects.map((p) => (p.path === path ? { ...p, trusted } : p));
    localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
    this.emit();
    if (before === trusted) return;
    const engine = this.engines.get(path);
    if (!engine) return;
    const busy = [...this.chats.values()].some((c) => c.project === path && c.busy);
    if (busy) {
      this.toast('Trust applies after the current reply finishes and you send again.', 'info');
      return;
    }
    this.engines.delete(path);
    for (const c of this.chats.values()) if (c.project === path) c.live = false;
    await engine.stop();
    this.emit();
  }

  removeProject(path: string): void {
    this.projects = this.projects.filter((p) => p.path !== path);
    localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
    const engine = this.engines.get(path);
    if (engine) {
      this.engines.delete(path);
      void engine.stop();
    }
    if (this.activeProject === path) this.selectProject(this.projects[0]?.path ?? null);
    this.emit();
  }

  selectProject(path: string | null): void {
    this.activeProject = path;
    this.persistUi();
    if (path) {
      void this.ensureEngine(path).catch(() => undefined);
      void this.loadFiles(path);
    }
    const chat = this.active();
    if (!chat || chat.project !== path || chat.sessionId) this.newChat();
    this.emit();
  }

  async loadFiles(path: string): Promise<void> {
    try {
      this.files.set(path, await native.listFiles(path, 12000));
      this.emit();
    } catch {
      /* not fatal */
    }
  }

  // ---- engines --------------------------------------------------------------
  ensureEngine(project: string): Promise<Engine> {
    const existing = this.engines.get(project);
    if (existing?.alive) return Promise.resolve(existing);
    const starting = this.engineStarting.get(project);
    if (starting) return starting;
    const p = (async () => {
      if (!this.exe) await this.locateEngine();
      if (!this.exe) {
        throw new Error('ramharness was not found. Set its path in Settings → Engine.');
      }
      const args = serveArgs(this.settings);
      if (this.isTrusted(project)) args.push('--trust-workspace');
      if (this.home) {
        const dir = joinPath(this.home, '.ramharness', 'desktop');
        const prompt = [ARTIFACTS_PROMPT];
        if (this.settings.generativeUi) {
          // The language reference is long, so it is a skill the model opens when it wants to
          // draw, not part of every call.
          for (const [name, text] of Object.entries(GENUI_PLUGIN)) await native.writeText(joinPath(dir, 'plugin', name), text);
          args.push('--plugin-dir', joinPath(dir, 'plugin'));
          prompt.push(GENUI_STUB);
        }
        // Too long for a command line on Windows: hand it over as a file.
        const file = joinPath(dir, 'app-prompt.md');
        await native.writeText(file, prompt.join('\n\n'));
        args.push('--append-system-prompt-file', file);
      }
      const engine = await Engine.start({
        exe: this.exe,
        workspace: project,
        args,
        env: engineEnv(this.settings),
      });
      engine.on((method, params) => this.onNotification(method, params));
      engine.onExit(() => {
        if (this.engines.get(project) === engine) this.engines.delete(project);
        for (const c of this.chats.values()) {
          if (c.project !== project) continue;
          c.live = false;
          if (c.busy) {
            c.busy = false;
            c.transcript.pushStatus(`The engine stopped. ${engine.lastError()}`.trim());
          }
          c.approvals = [];
          c.questions = [];
        }
        this.emit();
      });
      this.engines.set(project, engine);
      this.engineError = null;
      this.emit();
      return engine;
    })();
    this.engineStarting.set(project, p);
    p.catch((err) => {
      this.engineError = err instanceof Error ? err.message : String(err);
      this.emit();
    }).finally(() => this.engineStarting.delete(project));
    return p;
  }

  engineStatus(project: string | null): 'none' | 'starting' | 'ready' | 'error' {
    if (!project) return 'none';
    if (this.engines.get(project)?.alive) return 'ready';
    if (this.engineStarting.has(project)) return 'starting';
    return this.engineError ? 'error' : 'none';
  }

  private chatBySession(sessionId: unknown): Chat | undefined {
    if (typeof sessionId !== 'string') return undefined;
    for (const c of this.chats.values()) if (c.sessionId === sessionId) return c;
    return undefined;
  }

  private onNotification(method: string, params: Record<string, unknown>): void {
    switch (method) {
      case 'event': {
        const chat = this.chatBySession(params.session_id);
        if (!chat) return;
        const event = params.event as EngineEvent;
        if (event.kind === 'turn.started') chat.optimistic = null;
        if (chat.transcript.apply(event)) this.emit();
        return;
      }
      case 'approval/request': {
        const chat = this.chatBySession(params.session_id);
        if (!chat) return;
        const tool = String(params.tool ?? 'tool');
        if (chat.allowed.has(tool)) {
          void this.resolveApproval(chat, Number(params.approval_id), true);
          return;
        }
        chat.approvals.push({
          id: Number(params.approval_id),
          tool: String(params.tool ?? 'tool'),
          summary: String(params.summary ?? ''),
          timeoutSecs: Number(params.timeout_secs) || undefined,
          at: Date.now(),
        });
        this.attention(chat, `Needs approval: ${params.tool}`);
        this.emit();
        return;
      }
      case 'ask/question': {
        const chat = this.chatBySession(params.session_id);
        if (!chat) return;
        chat.questions.push({ id: Number(params.question_id), questions: (params.questions as Question['questions']) ?? [] });
        this.attention(chat, 'The agent has a question');
        this.emit();
        return;
      }
      case 'approval/resolved': {
        const id = Number(params.approval_id);
        for (const c of this.chats.values()) {
          c.approvals = c.approvals.filter((a) => a.id !== id);
          c.questions = c.questions.filter((q) => q.id !== id);
        }
        this.emit();
        return;
      }
      case 'session/model': {
        const chat = this.chatBySession(params.session_id);
        if (chat && typeof params.model === 'string') chat.model = params.model;
        this.emit();
        return;
      }
      case 'mcp/authorize':
        if (typeof params.url === 'string') void openUrl(params.url);
        return;
      default:
        return;
    }
  }

  private async attention(chat: Chat, text: string): Promise<void> {
    if (!this.settings.notifyOnDone || document.hasFocus()) return;
    try {
      let ok = await isPermissionGranted();
      if (!ok) ok = (await requestPermission()) === 'granted';
      if (ok) sendNotification({ title: this.chatTitle(chat) || 'ramharness', body: text });
    } catch {
      /* notifications are optional */
    }
  }

  // ---- sessions -------------------------------------------------------------
  async refreshSessions(): Promise<void> {
    if (!this.exe) return;
    try {
      const out = await native.cli(this.exe, ['sessions', '--json', '--limit', '300'], undefined, {});
      const rows = JSON.parse(out.stdout || '[]') as SessionRow[];
      // A subagent's session ("<parent>-task-N") belongs to its parent chat.
      this.sessions = rows.filter(
        (r) => r.event_count > 2 && !/-task-\d+$/.test(r.session_id) && !this.meta[r.session_id]?.deleted,
      );
      if (rows[0]?.session_dir) this.sessionRoot = rows[0].session_dir.replace(/[\\/][^\\/]+$/, '');
      this.emit();
    } catch {
      /* the list is a convenience */
    }
  }

  chatTitle(chat: Chat): string {
    if (chat.sessionId && this.meta[chat.sessionId]?.title) return this.meta[chat.sessionId].title!;
    return cleanTitle(chat.transcript.title || chat.optimistic?.text || '');
  }

  titleFor(sessionId: string): string | undefined {
    return this.meta[sessionId]?.title;
  }

  setMeta(sessionId: string, patch: Partial<SessionMeta>): void {
    this.meta = { ...this.meta, [sessionId]: { ...this.meta[sessionId], ...patch } };
    this.persistMeta();
    this.emit();
  }

  /** Fills in titles of listed sessions from their first prompt, a few at a time. */
  async fillTitles(ids: string[]): Promise<void> {
    const todo = ids.filter((id) => !this.meta[id]?.title && !this.titling.has(id)).slice(0, 6);
    if (!todo.length || !this.exe) return;
    for (const id of todo) this.titling.add(id);
    await Promise.all(
      todo.map(async (id) => {
        try {
          const out = await native.cli(this.exe!, ['log', id, '--json', '--full'], undefined, {});
          const data = JSON.parse(out.stdout) as { events: EngineEvent[] };
          const first = data.events.find((e) => e.kind === 'turn.started');
          const title = cleanTitle(String(first?.payload.prompt ?? '')) || 'Untitled';
          this.meta = { ...this.meta, [id]: { ...this.meta[id], title } };
        } catch {
          this.meta = { ...this.meta, [id]: { ...this.meta[id], title: 'Untitled' } };
        }
      }),
    );
    this.persistMeta();
    this.emit();
  }

  // ---- chats ----------------------------------------------------------------
  active(): Chat | undefined {
    return this.activeChat ? this.chats.get(this.activeChat) : undefined;
  }

  newChat(): void {
    this.view = 'chat';
    const current = this.active();
    if (current && !current.sessionId && !current.busy && current.project === (this.activeProject ?? '')) {
      this.emit();
      return;
    }
    const key = `new-${++chatCounter}`;
    this.chats.set(key, new Chat(key, this.activeProject ?? '', this.settings));
    this.activeChat = key;
    this.rightPanel = this.rightPanel === 'changes' || this.rightPanel === 'tasks' || this.rightPanel === 'artifacts' ? null : this.rightPanel;
    this.emit();
  }

  async openSession(sessionId: string): Promise<void> {
    this.view = 'chat';
    const existing = this.chatBySession(sessionId);
    if (existing) {
      this.activeChat = existing.key;
      if (existing.project && existing.project !== this.activeProject) {
        this.activeProject = existing.project;
        this.persistUi();
      }
      this.emit();
      return;
    }
    const project = this.meta[sessionId]?.project ?? this.activeProject ?? '';
    if (project && project !== this.activeProject) {
      this.activeProject = project;
      this.persistUi();
      void this.loadFiles(project);
    }
    const chat = new Chat(sessionId, project, this.settings);
    chat.sessionId = sessionId;
    chat.effort = this.meta[sessionId]?.effort ?? this.settings.effort;
    chat.temperature = this.meta[sessionId]?.temperature ?? this.settings.temperature;
    chat.loading = true;
    this.chats.set(sessionId, chat);
    this.activeChat = sessionId;
    this.emit();
    try {
      const out = await native.cli(this.exe ?? 'ramharness', ['log', sessionId, '--json', '--full'], undefined, {});
      const data = JSON.parse(out.stdout) as { events: EngineEvent[] };
      for (const e of data.events) chat.transcript.apply(e);
      chat.transcript.running = false;
      if (chat.transcript.model) chat.model = chat.transcript.model;
      if (!this.meta[sessionId]?.title && chat.transcript.title) this.setMeta(sessionId, { title: cleanTitle(chat.transcript.title) });
    } catch (err) {
      chat.transcript.pushStatus(`Could not read this chat: ${err}`);
    }
    chat.loading = false;
    this.keepArtifacts(chat);
    this.emit();
  }

  /** Makes sure the chat has a live engine session it can prompt. */
  private async prepare(chat: Chat): Promise<Engine> {
    if (!chat.project) throw new Error('Open a project folder first.');
    const engine = await this.ensureEngine(chat.project);
    if (chat.live && chat.sessionId) return engine;
    if (!chat.sessionId) {
      const { provider } = splitRoute(chat.model || this.settings.defaultModel);
      const res = await engine.request<{ session_id: string }>('session/start', provider ? { provider } : {});
      chat.sessionId = res.session_id;
      this.chats.delete(chat.key);
      this.chats.set(chat.key, chat);
      this.setMeta(res.session_id, { project: chat.project });
      chat.onStarted?.(res.session_id);
      const now = Date.now();
      this.sessions = [
        { session_id: res.session_id, status: 'open', event_count: 1, started_at_ms: now, updated_at_ms: now, session_dir: '' },
        ...this.sessions,
      ];
    } else {
      try {
        await engine.request('session/resume', { session_id: chat.sessionId });
      } catch (err) {
        if (!(err instanceof RpcError) || !/exists|already/i.test(err.message)) throw err;
      }
      if (!this.meta[chat.sessionId]?.project) this.setMeta(chat.sessionId, { project: chat.project });
    }
    await engine.request('session/attach', { session_id: chat.sessionId, client_id: 'desktop' });
    chat.live = true;
    // The session starts on the engine's defaults; carry over the chat's choices.
    // Always said, not only when it differs from the default: an engine that was busy when the
    // default changed still runs on the old one.
    if (chat.model && splitRoute(chat.model).model) {
      await engine.request('session/model', { session_id: chat.sessionId, model: chat.model, confirm: true }).catch((e) =>
        this.toast(`Model: ${e.message}`, 'error'),
      );
    }
    if (chat.effort || chat.temperature !== null) await this.sendModelSettings(chat, engine);
    if (chat.plan || chat.mode !== this.settings.permissionMode) {
      const params: Record<string, unknown> = { session_id: chat.sessionId, plan: chat.plan };
      if (chat.mode !== 'default') params.permission_mode = chat.mode;
      await engine.request('session/mode', params).catch((e) => this.toast(`Mode: ${e.message}`, 'error'));
    }
    return engine;
  }

  async send(chat: Chat, text: string, images: Attachment[] = []): Promise<void> {
    const message = text.trim();
    if (!message && !images.length) return;
    if (chat.busy) {
      if (!message.startsWith('/') && !images.length && chat.sessionId) {
        try {
          const engine = await this.ensureEngine(chat.project);
          await engine.request('session/steer', { session_id: chat.sessionId, message });
          chat.transcript.pendingSteer(message);
          this.emit();
          return;
        } catch {
          /* the turn just ended: queue it */
        }
      }
      chat.queue.push({ text: message, images });
      this.emit();
      return;
    }
    chat.busy = true;
    chat.optimistic = { text: message || '(image)', images };
    chat.transcript.nextImages = images.map((i) => i.dataUrl);
    if (chat.sessionId && !this.meta[chat.sessionId]?.title) this.setMeta(chat.sessionId, { title: cleanTitle(message) });
    this.emit();
    try {
      const engine = await this.prepare(chat);
      if (chat.sessionId && !this.meta[chat.sessionId]?.title) this.setMeta(chat.sessionId, { title: cleanTitle(message) });
      await engine.request('session/prompt', {
        session_id: chat.sessionId,
        prompt: message || 'Look at the attached image.',
        images: images.map((i) => i.dataUrl),
      });
      await this.catchUp(chat, engine);
    } catch (err) {
      chat.optimistic = null;
      chat.transcript.running = false;
      chat.transcript.pushStatus(err instanceof Error ? err.message : String(err));
    } finally {
      chat.busy = false;
      chat.optimistic = null;
      this.keepArtifacts(chat);
      this.emit();
      void this.refreshSessions();
      if (!document.hasFocus() && this.settings.notifyOnDone) void this.attention(chat, 'Finished');
    }
    const next = chat.queue.shift();
    if (next) await this.send(chat, next.text, next.images);
  }

  private async catchUp(chat: Chat, engine: Engine): Promise<void> {
    if (!chat.sessionId) return;
    try {
      const res = await engine.request<{ events: EngineEvent[] }>('session/events', {
        session_id: chat.sessionId,
        since: chat.transcript.lastSeq + 1,
      });
      for (const e of res.events ?? []) chat.transcript.apply(e);
    } catch {
      /* best effort */
    }
  }

  async cancel(chat: Chat): Promise<void> {
    chat.queue = [];
    if (!chat.sessionId || !chat.busy) return;
    const engine = this.engines.get(chat.project);
    await engine?.request('session/cancel', { session_id: chat.sessionId }).catch(() => undefined);
  }

  async resolveApproval(chat: Chat, id: number, approve: boolean, always = false): Promise<void> {
    if (approve && always) {
      const tool = chat.approvals.find((a) => a.id === id)?.tool;
      if (tool) chat.allowed.add(tool);
    }
    chat.approvals = chat.approvals.filter((a) => a.id !== id);
    this.emit();
    const engine = this.engines.get(chat.project);
    await engine
      ?.request('approval/resolve', { approval_id: id, decision: approve ? 'approve' : 'deny' })
      .catch((e) => this.toast(String(e.message ?? e), 'error'));
  }

  async answer(chat: Chat, id: number, answers: Record<string, string | string[]> | null): Promise<void> {
    chat.questions = chat.questions.filter((q) => q.id !== id);
    this.emit();
    const engine = this.engines.get(chat.project);
    await engine
      ?.request('approval/resolve', {
        approval_id: id,
        decision: answers ? 'approve' : 'deny',
        arguments: answers ? { answers } : undefined,
      })
      .catch((e) => this.toast(String(e.message ?? e), 'error'));
  }

  async setModel(chat: Chat, route: string): Promise<void> {
    chat.model = route;
    this.emit();
    if (chat.live && chat.sessionId) {
      const engine = this.engines.get(chat.project);
      try {
        await engine?.request('session/model', { session_id: chat.sessionId, model: route, confirm: true });
        this.toast(chat.busy ? `${modelName(route)} answers from the next turn.` : `Now using ${modelName(route)}.`, 'ok');
      } catch (e) {
        this.toast(`Could not switch model: ${(e as Error).message}`, 'error');
      }
    }
  }

  private async sendModelSettings(chat: Chat, engine: Engine | undefined): Promise<void> {
    const params: Record<string, unknown> = { session_id: chat.sessionId };
    if (chat.effort) params.effort = chat.effort;
    if (chat.temperature !== null) params.temperature = chat.temperature;
    await engine?.request('session/settings', params).catch((e) =>
      this.toast(`Effort and temperature need a newer engine: ${(e as Error).message}`, 'error'),
    );
  }

  /** Changes how hard the model thinks and how varied it is, from its next step. */
  async setModelSettings(chat: Chat, patch: { effort?: Effort; temperature?: number | null }): Promise<void> {
    if (patch.effort !== undefined) chat.effort = patch.effort;
    if (patch.temperature !== undefined) chat.temperature = patch.temperature;
    chat.transcript.ignored = [];
    // New chats start where this one was left, as they do with the model.
    this.settings = { ...this.settings, effort: chat.effort, temperature: chat.temperature };
    saveSettings(this.settings);
    if (chat.sessionId) this.setMeta(chat.sessionId, { effort: chat.effort, temperature: chat.temperature });
    this.emit();
    if (chat.live && chat.sessionId) await this.sendModelSettings(chat, this.engines.get(chat.project));
  }

  async setMode(chat: Chat, patch: { plan?: boolean; mode?: PermissionMode }): Promise<void> {
    if (patch.plan !== undefined) chat.plan = patch.plan;
    if (patch.mode !== undefined) chat.mode = patch.mode;
    this.emit();
    if (chat.live && chat.sessionId) {
      const params: Record<string, unknown> = { session_id: chat.sessionId, plan: chat.plan };
      if (chat.mode !== 'default') params.permission_mode = chat.mode;
      try {
        await this.engines.get(chat.project)?.request('session/mode', params);
      } catch (e) {
        this.toast(`Could not change mode: ${(e as Error).message}`, 'error');
      }
    }
  }

  async addDir(chat: Chat, dir: string): Promise<void> {
    try {
      const engine = await this.prepare(chat);
      await engine.request('session/add_dir', { session_id: chat.sessionId, directory: dir });
      this.toast(`Added ${dir}`, 'ok');
    } catch (e) {
      this.toast(`Could not add folder: ${(e as Error).message}`, 'error');
    }
  }

  async rewind(chat: Chat, checkpoint: string): Promise<void> {
    if (!chat.sessionId || !this.exe) return;
    const engine = chat.live ? this.engines.get(chat.project) : undefined;
    if (engine) {
      // An open session is rewound by its own engine (`session/rewind`): a second process could
      // not open the session's log while the engine holds it.
      try {
        const params: Record<string, unknown> = { session_id: chat.sessionId, apply: true };
        if (checkpoint) params.checkpoint = Number(checkpoint);
        await engine.request('session/rewind', params);
        this.toast('Files restored to before that turn.', 'ok');
        void this.loadFiles(chat.project);
      } catch (e) {
        this.toast((e as Error).message || 'Rewind failed', 'error');
      }
      return;
    }
    const args = ['rewind', '--session-id', chat.sessionId, '--yes', '--workspace', chat.project];
    if (checkpoint) args.push('--checkpoint', checkpoint);
    const out = await native.cli(this.exe, args, chat.project, {});
    if (out.code === 0) {
      this.toast('Files restored to before that turn.', 'ok');
      void this.loadFiles(chat.project);
    }
    else this.toast(out.stderr.trim() || 'Rewind failed', 'error');
  }

  async deleteSession(sessionId: string): Promise<void> {
    const chat = this.chatBySession(sessionId);
    if (chat?.live) {
      await this.engines.get(chat.project)?.request('session/end', { session_id: sessionId }).catch(() => undefined);
    }
    if (chat) this.chats.delete(chat.key);
    this.setMeta(sessionId, { deleted: true });
    this.saveLibrary(this.library.filter((e) => e.sessionId !== sessionId));
    this.sessions = this.sessions.filter((s) => s.session_id !== sessionId);
    if (this.sessionRoot) await native.deleteSession(this.sessionRoot, sessionId).catch(() => undefined);
    if (chat && this.activeChat === chat.key) this.newChat();
    this.emit();
  }

  // ---- ui -------------------------------------------------------------------
  toggleSidebar(): void {
    this.sidebar = !this.sidebar;
    this.persistUi();
    this.emit();
  }
  /** Opens a panel tab, without toggling. */
  showPanel(panel: Exclude<RightPanel, null>): void {
    this.rightPanel = panel;
    this.lastPanel = panel;
    this.emit();
  }

  /** The top bar's panel button: reopens the last tab. */
  togglePanel(): void {
    this.rightPanel = this.rightPanel ? null : this.lastPanel;
    this.emit();
  }

  setRightWidth(px: number): void {
    this.rightWidth = Math.round(Math.max(320, Math.min(px, window.innerWidth - 420)));
    this.persistUi();
    this.emit();
  }

  setRight(panel: RightPanel): void {
    if (panel) this.lastPanel = panel;
    this.rightPanel = this.rightPanel === panel ? null : panel;
    this.emit();
  }
  openSettings(page: SettingsPage | null): void {
    this.settingsPage = page;
    this.paletteOpen = false;
    this.emit();
  }
  setPalette(open: boolean): void {
    this.paletteOpen = open;
    this.emit();
  }

  /** Runs the CLI in the active project, for the settings pages. */
  async cli(args: string[], project = this.activeProject ?? undefined) {
    if (!this.exe) await this.locateEngine();
    if (!this.exe) throw new Error('ramharness was not found');
    return native.cli(this.exe, args, project, engineEnv(this.settings));
  }

  async cliJson<T>(args: string[]): Promise<T> {
    const ws = this.activeProject;
    const out = await this.cli(ws ? [...args, '--json', '--workspace', ws] : [...args, '--json']);
    if (out.code !== 0) throw new Error(out.stderr.trim() || `ramharness ${args.join(' ')} failed`);
    return JSON.parse(out.stdout) as T;
  }
}

/** Sets the page's theme and says whether it is the dark one. */
function applyTheme(theme: AppSettings['theme']): boolean {
  if (typeof document === 'undefined') return false;
  const dark = theme === 'dark' || (theme === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  return dark;
}

export function cleanTitle(text: string): string {
  const { text: said, files } = splitFiles(text);
  const t = (said || files.join(', ')).replace(/\s+/g, ' ').trim();
  return t.length > 80 ? t.slice(0, 77) + '…' : t;
}

export const store = new Store();

export function useStore(): Store {
  useSyncExternalStore(store.subscribe, () => store.version);
  return store;
}
