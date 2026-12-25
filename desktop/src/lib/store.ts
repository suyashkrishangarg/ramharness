// App state: projects, chats, engines and the UI around them. Components read it
// through `useStore()` and call its methods; every change bumps `version`.

import { chatOf } from './usage';
import { addWorktree, isRepo, removeWorktree } from './worktree';
import { useSyncExternalStore } from 'react';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { openUrl } from '@tauri-apps/plugin-opener';
import { isPermissionGranted, requestPermission, sendNotification } from '@tauri-apps/plugin-notification';
import { type Attachment, Chat, type Job, type Project, type Question, type SessionMeta, type SessionRow } from './chat';
import { baseName, fullPath, joinPath, native, type FileEntry } from './bridge';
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
import type { EngineEvent } from './transcript';
import { artifactBlocks } from './genui';
import { GENUI_PLUGIN, GENUI_STUB } from './genui-skill';
import { ARTIFACTS_PROMPT, type Artifact, type ArtifactKind, collect } from './artifacts';
import { keys } from './platform';
import { type Schedule, nextRun } from './schedules';
import { type ShortcutId, keysOf } from './shortcuts';
import { cleanTitle } from './attach';
import { branchAt, family, isListed, root } from './branches';
import { stills } from './stills';
import { Updater } from './updater';
import { type ModelSettings, type ProviderInfo, merged, modelIdOf, modelName, nameProviders, patched, providerOf, settingsFor, settingsOn } from './models';

export * from './chat';

/** What the middle of the window shows. */
export type View = 'chat' | 'library' | 'scheduled' | 'plugins';

/** A stop in the back and forward history: a page, or a chat by its key. */
interface Place {
  view: View;
  chat: string | null;
}

/** How the sidebar lists chats. */
export interface ListOptions {
  scope: 'all' | 'project';
  group: 'date' | 'project';
  archived: boolean;
}

/** One artifact in the library: enough to list it and open its chat. */
export interface LibraryEntry {
  id: string;
  title: string;
  kind: ArtifactKind;
  sessionId: string;
  at: number;
  /** Where it is on the disk, when it is a file. */
  file?: string;
}

export const libraryKey = (e: Pick<LibraryEntry, 'sessionId' | 'id'>): string => `${e.sessionId}/${e.id}`;

export type RightPanel = null | 'side' | 'terminal' | 'preview' | 'artifacts' | 'changes' | 'files' | 'tasks' | 'info';
/** The tabs of the Plugins page. The rest are pages of the settings window. */
export const ADDON_TABS = ['plugins', 'connectors', 'skills', 'commands', 'agents', 'hooks'] as const;
export type AddonTab = (typeof ADDON_TABS)[number];

export type SettingsPage =
  | 'general'
  | 'models'
  | 'keys'
  | 'permissions'
  | AddonTab
  | 'memory'
  | 'usage'
  | 'engine'
  | 'shortcuts'
  | 'about';

export interface ChatMatch {
  session_id: string;
  who: 'you' | 'agent';
  text: string;
}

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
const LOCAL_PROVIDERS = new Set(['raminfer', 'ollama']);
export type Readiness = 'key' | 'local' | 'missing' | 'unknown';

export { providerOf };

const PROJECTS_KEY = 'ramharness.projects.v1';
const META_KEY = 'ramharness.meta.v1';
const UI_KEY = 'ramharness.ui.v1';
interface SavedUi {
  project?: string;
  sidebar?: boolean;
  right?: number;
  zoom?: number;
  list?: Partial<ListOptions>;
}
const CATALOG_KEY = 'ramharness.models.v2';
const LIBRARY_KEY = 'ramharness.artifacts.v1';
const SCHEDULES_KEY = 'ramharness.schedules.v1';
/** Folders of worktrees made for chats, to the project each belongs to. */
const WORKTREES_KEY = 'ramharness.worktrees.v1';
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
const ui = readJson<SavedUi>(UI_KEY, {});

/** `default` has a name of its own in the engine: left out, the chat would keep its old mode. */
const modeParams = (chat: Chat) => ({
  session_id: chat.sessionId,
  plan: chat.plan,
  permission_mode: chat.mode === 'default' ? 'sandbox-only' : chat.mode,
});

export class Store {
  version = 0;
  settings: AppSettings = loadSettings();
  projects: Project[] = readJson<Project[]>(PROJECTS_KEY, []);
  activeProject: string | null = ui.project ?? null;
  meta: Record<string, SessionMeta> = readJson(META_KEY, {});
  private rows: SessionRow[] = [];
  private listedRows = { rows: this.rows, meta: this.meta, list: this.rows };
  chats = new Map<string, Chat>();
  activeChat: string | null = null;
  home = '';
  /** Where chats without a project folder work: the files they make are easy to find there. */
  looseFolder = '';
  exe: string | null = null;
  sessionRoot = '';
  engines = new Map<string, Engine>();
  engineStarting = new Map<string, Promise<Engine>>();
  engineError: string | null = null;
  files = new Map<string, FileEntry[]>();
  sidebar = ui.sidebar ?? true;
  /** Width of the panel beside the chat, in pixels. */
  rightWidth = ui.right ?? 460;
  /** How large the whole window is drawn; 1 is its usual size. */
  zoom = ui.zoom ?? 1;
  list: ListOptions = { scope: 'all', group: 'date', archived: false, ...ui.list };
  view: View = 'chat';
  addon: AddonTab = 'plugins';
  /** The resolved theme, set before anything renders with it. */
  dark = applyTheme(this.settings.theme);
  artifactId: string | null = null;
  library: LibraryEntry[] = readJson<LibraryEntry[]>(LIBRARY_KEY, []);
  schedules: Schedule[] = readJson<Schedule[]>(SCHEDULES_KEY, []);
  /** The open panel of each chat: what stands beside one says nothing about the next. */
  private panels = new Map<string, RightPanel>();
  get rightPanel(): RightPanel {
    return this.panels.get(this.activeChat ?? '') ?? null;
  }
  set rightPanel(panel: RightPanel) {
    this.panels.set(this.activeChat ?? '', panel);
  }
  lastPanel: Exclude<RightPanel, null> = 'files';
  settingsPage: SettingsPage | null = null;
  /** Which cloud keys are saved or in the environment, by key name. */
  keys: Record<string, boolean> = {};
  /** The routing file's default route, used when no model is chosen. */
  engineDefault = '';
  paletteOpen = false;
  searchQuery = '';
  toasts: Toast[] = [];
  ready = false;
  /** Desktop updates: a quiet check after start, a manual one in About. */
  updater = new Updater(() => this.emit());
  private listeners = new Set<() => void>();
  private signature = engineSignature(this.settings);
  private titling = new Set<string>();

  /** The chats to list: one version of each, without side chats. */
  get sessions(): SessionRow[] {
    const { rows, meta } = this;
    if (this.listedRows.rows !== rows || this.listedRows.meta !== meta) {
      this.listedRows = { rows, meta, list: rows.filter((r) => isListed(meta, r.session_id)) };
    }
    return this.listedRows.list;
  }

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
    localStorage.setItem(UI_KEY, JSON.stringify({ project: this.activeProject ?? undefined, sidebar: this.sidebar, right: this.rightWidth, zoom: this.zoom, list: this.list } satisfies SavedUi));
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
    }, Math.max(tone === 'error' ? 7000 : 3500, text.length * 70));
  }

  // ---- start up -------------------------------------------------------------
  async init(): Promise<void> {
    this.home = (await native.homeDir()) ?? '';
    this.looseFolder = this.home ? joinPath(this.home, 'ramharness') : '';
    this.sessionRoot = this.home ? joinPath(this.home, '.ramharness', 'ram-events') : '';
    const [, , launched] = await Promise.all([this.locateEngine(), this.refreshKeys(), native.launchFolder().catch(() => null)]);
    nameProviders(this.listed.providers);
    this.chooseFirstDefault();
    // Providers add models all the time: ask at the start, and again when the user comes back.
    void this.loadCatalog(5 * 60_000);
    window.addEventListener('focus', () => void this.loadCatalog(30 * 60_000));
    if (launched) {
      if (!this.projects.some((p) => p.path === launched)) {
        this.projects = [...this.projects, { path: launched, name: baseName(launched) }];
        localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
      }
      this.activeProject = launched;
    }
    if (this.activeProject && !this.projects.some((p) => p.path === this.activeProject)) this.activeProject = null;
    this.ready = true;
    this.emit();
    void native.editors().then((list) => { this.editors = list ?? []; this.emit(); }, () => undefined);
    void listen<string>('open-folder', (e) => this.addProject(e.payload)).catch(() => undefined);
    void listen<string>('quick-ask', (e) => this.quickAsk(e.payload)).catch(() => undefined);
    this.applyShell();
    if (this.zoom !== 1) this.setZoom(this.zoom);
    // Only inside the app: a browser preview has no updater.
    if ('__TAURI_INTERNALS__' in window) setTimeout(() => void this.updater.check(false), 8000);
    await this.refreshSessions();
    // Side chats last as long as the app is open, temporary ones no longer than that.
    for (const [id, m] of Object.entries(this.meta)) if ((m.side || m.temporary) && !m.deleted) void this.deleteOne(id);
    if (this.activeProject) {
      void this.ensureEngine(this.activeProject).catch(() => undefined);
      void this.loadFiles(this.activeProject);
    }
    this.newChat();
    window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => this.applyTheme());
    this.runDueSchedules();
    setInterval(() => this.runDueSchedules(), 20_000);
    this.subscribe(this.holdAwake);
  }

  /** Tells the native side about the tray and the quick question keys. */
  private applyShell(): void {
    void native.stayInTray(this.settings.stayInTray).catch(() => undefined);
    void native.quickKeys(this.settings.quickKeys).catch((e) => this.toast(String(e), 'error'));
  }

  private awake = false;
  /** Holds off sleep while a reply runs, but not while it waits for the user. */
  private holdAwake = (): void => {
    const want = this.settings.keepAwake && [...this.chats.values()].some((c) => c.busy && !c.approvals.length && !c.questions.length);
    if (want === this.awake) return;
    this.awake = want;
    void native.keepAwake(want).catch(() => undefined);
  };

  /** A question from the box that opens anywhere: a new chat without a folder. */
  private quickAsk(text: string): void {
    this.selectProject(null);
    this.newChat();
    const chat = this.active();
    if (chat) void this.send(chat, text);
  }

  /** Code editors found on this computer, as [command, name]. */
  editors: [string, string][] = [];
  async openInEditor(folder: string, file?: string): Promise<void> {
    const [command] = this.editors[0] ?? [];
    if (command) await native.openInEditor(command, folder, file).catch((e) => this.toast(String(e), 'error'));
  }

  private applyTheme(): void {
    this.dark = applyTheme(this.settings.theme);
    this.emit();
  }

  /** Draws the whole window larger or smaller, between half and double its size. */
  setZoom(zoom: number): void {
    this.zoom = Math.min(2, Math.max(0.5, Math.round(zoom * 10) / 10));
    this.persistUi();
    this.emit();
    void getCurrentWebview().setZoom(this.zoom).catch(() => undefined);
  }

  toggleTheme(): void {
    this.update({ theme: this.dark ? 'light' : 'dark' });
  }

  /** The keys of an action the way this computer writes them; '' when it has none. */
  keysFor(id: ShortcutId): string {
    return keys(keysOf(id, this.settings.shortcuts));
  }
  /** A tooltip with the action's keys behind it. */
  tip(text: string, id: ShortcutId): string {
    const k = this.keysFor(id);
    return k ? `${text} (${k})` : text;
  }

  // ---- views ----------------------------------------------------------------
  setView(view: View): void {
    this.view = view;
    this.visit();
    this.emit();
  }

  setList(patch: Partial<ListOptions>): void {
    this.list = { ...this.list, ...patch };
    this.persistUi();
    this.emit();
  }

  // ---- back and forward -----------------------------------------------------
  private places: Place[] = [];
  private at = -1;

  /** Remembers where the user is now, dropping whatever was ahead. */
  private visit(): void {
    const here = { view: this.view, chat: this.view === 'chat' ? this.activeChat : null };
    for (const c of this.chats.values()) {
      if (here.chat && c.temporary && c.sessionId && !c.busy && c.key !== here.chat) void this.deleteSession(c.sessionId);
    }
    const last = this.places[this.at];
    if (last?.view === here.view && last.chat === here.chat) return;
    this.places = [...this.places.slice(0, this.at + 1), here].slice(-50);
    this.at = this.places.length - 1;
  }

  private placeExists = (p: Place) => p.view !== 'chat' || (!!p.chat && this.chats.has(p.chat));

  canGo(step: 1 | -1): boolean {
    const ahead = step > 0 ? this.places.slice(this.at + 1) : this.places.slice(0, Math.max(0, this.at));
    return ahead.some(this.placeExists);
  }

  go(step: 1 | -1): void {
    let i = this.at + step;
    while (this.places[i] && !this.placeExists(this.places[i])) i += step;
    const place = this.places[i];
    if (!place) return;
    this.at = i;
    this.view = place.view;
    if (place.chat) this.show(this.chats.get(place.chat)!);
    this.emit();
  }

  /** Brings a chat to the front, with its project. */
  private show(chat: Chat): void {
    this.view = 'chat';
    this.activeChat = chat.key;
    if (chat.sessionId && this.meta[chat.sessionId]?.unread) this.setMeta(chat.sessionId, { unread: false });
    const project = this.projectAt(chat.project)?.path ?? null;
    if (project !== this.activeProject) {
      this.activeProject = project;
      this.persistUi();
      if (project) void this.loadFiles(project);
    }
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
    const active = this.active();
    if (active && chat.sessionId && active.side === chat.sessionId) this.keepSide(active);
    this.activeChat = chat.key;
    this.artifactId = id;
    this.showPanel('artifacts');
  }

  private keepArtifacts(chat: Chat): void {
    if (!chat.sessionId) return;
    const sessionId = chat.sessionId;
    const known = new Map(this.library.map((e) => [libraryKey(e), e]));
    let changed = false;
    for (const a of this.artifacts(chat)) {
      const key = libraryKey({ sessionId, id: a.id });
      const file = a.path && fullPath(chat.project, a.path);
      const old = known.get(key);
      if (!file && !a.open) void stills.put(key, a.versions[a.versions.length - 1]);
      if (old?.title === a.title && old.file === file) continue;
      known.set(key, { id: a.id, title: a.title, kind: a.kind, sessionId, at: old?.at ?? Date.now(), file });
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
    void stills.drop(libraryKey(e));
    this.saveLibrary(this.library.filter((x) => x !== e));
  }

  async openArtifact(e: LibraryEntry): Promise<void> {
    await this.openSession(e.sessionId);
    const chat = this.openChat(e.sessionId);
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
    if (task.project !== this.looseFolder && !this.projects.some((p) => p.path === task.project)) {
      this.toast(`"${task.name}" did not run: its project is no longer in the list.`, 'error');
      return;
    }
    const key = `new-${++chatCounter}`;
    const chat = new Chat(key, task.project, this.settings);
    chat.model = task.model || this.settings.defaultModel;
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
        this.engineDefault = typeof route === 'string' && route !== 'echo' ? route : '';
      } catch {
        this.engineDefault = '';
      }
    }
    this.emit();
  }

  /** What each provider offers, from `ramharness models`, and when each model first showed up. */
  private listed = { providers: [] as ProviderInfo[], since: {} as Record<string, number>, at: 0, ...readJson<object>(CATALOG_KEY, {}) };
  catalogLoading = false;
  get catalog(): ProviderInfo[] {
    return this.listed.providers;
  }
  get catalogAt(): number {
    return this.listed.at;
  }

  /** Asks the providers again when the list is older than `maxAge`. The old list stays up meanwhile. */
  async loadCatalog(maxAge = 0): Promise<void> {
    if (this.catalogLoading || Date.now() - this.listed.at < maxAge) return;
    this.catalogLoading = true;
    this.emit();
    try {
      const out = await this.cli(['models', '--json']);
      if (out.code !== 0) throw new Error(out.stderr.trim() || 'the engine could not list models');
      const fresh = (JSON.parse(out.stdout) as { providers: ProviderInfo[] }).providers;
      this.listed = { ...merged(this.listed, fresh, Date.now()), at: Date.now() };
      nameProviders(this.listed.providers);
      localStorage.setItem(CATALOG_KEY, JSON.stringify(this.listed));
      this.chooseFirstDefault();
    } catch (e) {
      if (!maxAge) this.toast(`Could not list models: ${(e as Error).message}`, 'error');
    } finally {
      this.catalogLoading = false;
      this.emit();
    }
  }

  /** Whether the provider added this model in the last two weeks. */
  isNewModel(route: string): boolean {
    const seen = Math.max(this.listed.since[route] ?? 0, (this.modelInfo(route)?.created ?? 0) * 1000);
    return Date.now() - seen < 14 * 86_400_000;
  }

  settingsFor(route: string) {
    return settingsFor(route, this.catalog.find((p) => p.name === providerOf(route)));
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

  /** Whether something can answer in `chat`; else it shows where to add a provider. */
  hasModel(chat: Chat): boolean {
    if (chat.model || this.defaultRoute) return true;
    this.toast('Connect a model first. Your message stays in the box.');
    // The start page has the choice on it; elsewhere it is in the settings.
    const setup = document.querySelector<HTMLElement>('.setup button');
    if (setup) setup.focus();
    else this.openSettings('keys');
    return false;
  }

  /** Notes a picked model for the short menu. */
  usedModel(route: string): void {
    this.update({ recentModels: [route, ...this.settings.recentModels.filter((r) => r !== route)].slice(0, 6) });
  }

  readiness(route: string): Readiness {
    const provider = providerOf(route || this.engineDefault);
    if (LOCAL_PROVIDERS.has(provider)) return 'local';
    // Signed in rather than given a key; the engine knows.
    if (provider === 'chatgpt') return this.catalog.find((p) => p.name === provider)?.configured ? 'key' : 'missing';
    const key = PROVIDER_KEYS[provider];
    if (!key) return 'unknown';
    return this.keys[key] ? 'key' : 'missing';
  }

  /** The route a new chat uses: the model picked last, else the default. */
  get newChatRoute(): string {
    return this.settings.lastModel || this.defaultRoute;
  }

  /** The route the engines start with. */
  get defaultRoute(): string {
    return this.settings.defaultModel || this.engineDefault;
  }

  /** On a fresh install no model is chosen: start with the first favorite that has a key, or the
   * first provider that lists models. */
  private chooseFirstDefault(): void {
    if (this.defaultRoute) return;
    const listed = this.catalog.find((p) => p.configured && p.models.length > 0);
    const works = (m: string) => this.readiness(m) === 'key' && !this.catalog.find((p) => p.name === providerOf(m))?.error;
    const ready = this.settings.favoriteModels.find(works) ?? (listed && `${listed.name}:${listed.models.some((m) => m.id === listed.default_model) ? listed.default_model : listed.models[0].id}`);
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
    if ('stayInTray' in patch || 'quickKeys' in patch) this.applyShell();
    if ('theme' in patch) this.dark = applyTheme(this.settings.theme);
    const sig = engineSignature(this.settings);
    if (sig !== this.signature) {
      this.signature = sig;
      if ('enginePath' in patch) void this.locateEngine();
      this.renewing = this.renewEngines();
    }
    this.emit();
  }
  private renewing: Promise<void> = Promise.resolve();

  /** Lets commands use the internet, from the next message on. */
  async allowInternet(): Promise<void> {
    this.update({ allowNetwork: true });
    await this.renewing;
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
    const state = this.updater.state;
    if (state.phase === 'ready' && state.failed) this.toast('The update was not installed. Try again, or download it.', 'error');
  }

  /** Engines started before something they must know changed. */
  private stale = new Set<Engine>();

  /** Stops engines so that the next message starts them with what is set now. One with a reply
   * running is stopped when the reply ends, one still starting once it has started. */
  async renewEngines(folders = new Set([...this.engines.keys(), ...this.engineStarting.keys()])): Promise<void> {
    for (const folder of folders) {
      const renew = (engine: Engine) => {
        this.stale.add(engine);
        return this.stopStale(folder);
      };
      void this.engineStarting.get(folder)?.then(renew).catch(() => undefined);
      const engine = this.engines.get(folder);
      if (engine) await renew(engine);
    }
    this.emit();
  }

  private async stopStale(folder: string): Promise<void> {
    const engine = this.engines.get(folder);
    if (!engine || !this.stale.has(engine)) return;
    const chats = [...this.chats.values()].filter((c) => c.project === folder);
    if (chats.some((c) => c.busy)) return;
    this.stale.delete(engine);
    this.engines.delete(folder);
    for (const c of chats) c.live = false;
    await engine.stop();
  }

  // ---- projects -------------------------------------------------------------
  addProject(path: string): void {
    if (!this.projects.some((p) => p.path === path)) {
      this.projects = [...this.projects, { path, name: baseName(path) }];
      localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
    }
    this.selectProject(path);
  }

  private worktrees = readJson<Record<string, string>>(WORKTREES_KEY, {});
  /** Projects that are Git repositories with a commit to start a worktree from. */
  repos = new Set<string>();

  private saveWorktrees(next: Record<string, string>): void {
    this.worktrees = next;
    localStorage.setItem(WORKTREES_KEY, JSON.stringify(next));
  }

  /** The project a folder belongs to: itself, or the one its worktree was made from. */
  homeOf(path: string): string {
    return this.worktrees[path] ?? path;
  }

  projectAt(path: string | undefined): Project | undefined {
    const home = path && this.homeOf(path);
    return this.projects.find((p) => p.path === home);
  }

  isTrusted(path: string | null): boolean {
    // The app made the loose folder itself, so there is nothing in it to distrust.
    return path === this.looseFolder || this.projectAt(path ?? undefined)?.trusted === true;
  }

  /** The blocked call after which the user chose to leave the folder untrusted. */
  cardLeft = '';
  leaveCard(call: string): void {
    this.cardLeft = call;
    this.emit();
  }

  /** Records the trust decision and restarts the folder's engines with it. False when a running
   * reply has to end first. */
  async setTrust(path: string, trusted: boolean): Promise<boolean> {
    const before = this.isTrusted(path);
    this.projects = this.projects.map((p) => (p.path === path ? { ...p, trusted } : p));
    localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
    this.emit();
    if (before === trusted) return true;
    const busy = [...this.chats.values()].some((c) => c.busy && this.homeOf(c.project) === path);
    if (busy) {
      this.toast(trusted ? 'Commands can run once the current reply ends.' : 'Commands stop working once the current reply ends.', 'info');
    }
    await this.renewEngines(new Set([...this.engines.keys(), ...this.engineStarting.keys()].filter((f) => this.homeOf(f) === path)));
    return !busy;
  }

  removeProject(path: string): void {
    this.projects = this.projects.filter((p) => p.path !== path);
    localStorage.setItem(PROJECTS_KEY, JSON.stringify(this.projects));
    const engine = this.engines.get(path);
    if (engine) {
      this.engines.delete(path);
      void engine.stop();
    }
    if (this.activeProject === path) this.selectProject(null);
    this.emit();
  }

  selectProject(path: string | null): void {
    this.activeProject = path;
    this.persistUi();
    if (path) {
      void this.ensureEngine(path).catch(() => undefined);
      void this.loadFiles(path);
    }
    // A chat that has not started moves along, with what was typed in it.
    const chat = this.active();
    if (chat && !chat.sessionId && !chat.busy) {
      chat.project = this.folder;
      chat.worktree = false;
    } else this.newChat();
    this.emit();
  }

  /** The folder new chats work in. */
  get folder(): string {
    return this.activeProject ?? this.looseFolder;
  }

  /** The folder for chats without a project is made when something first needs it. */
  async makeFolder(path: string): Promise<void> {
    if (path !== this.looseFolder) return;
    await native.writeText(joinPath(path, '.ramharness-chats'), 'Chats in the ramharness app that have no project folder keep their files here.\n');
  }

  async loadFiles(path: string): Promise<void> {
    try {
      this.files.set(path, await native.listFiles(path, 12000));
      if (path !== this.looseFolder && (await isRepo(path))) this.repos.add(path);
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
      if (project === this.looseFolder) args.push('--no-project');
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
      await this.makeFolder(project);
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
          c.jobs = [];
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

  private jobTimers = new Map<string, ReturnType<typeof setTimeout>>();

  /** Asks what runs in the background, soon; and again while something does. */
  private watchJobs(chat: Chat, after: number): void {
    if (this.jobTimers.has(chat.key)) return;
    this.jobTimers.set(chat.key, setTimeout(() => {
      this.jobTimers.delete(chat.key);
      void this.loadJobs(chat);
    }, after));
  }

  async loadJobs(chat: Chat, stop?: string): Promise<void> {
    const engine = this.engines.get(chat.project);
    let jobs: Job[] = [];
    if (engine?.alive && chat.sessionId) {
      try {
        jobs = (await engine.request<{ jobs: Job[] }>('session/jobs', { session_id: chat.sessionId, ...(stop ? { stop } : {}) })).jobs ?? [];
      } catch (e) {
        if (stop) this.toast(`Not stopped: ${e instanceof Error ? e.message : e}`, 'error');
      }
    }
    const changed = jobs.length > 0 || chat.jobs.length > 0;
    chat.jobs = jobs;
    if (jobs.length) this.watchJobs(chat, 5000);
    if (changed) this.emit();
  }

  /** The chat of a session that is loaded in the app. */
  openChat(sessionId: unknown): Chat | undefined {
    if (typeof sessionId !== 'string') return undefined;
    for (const c of this.chats.values()) if (c.sessionId === sessionId) return c;
    return undefined;
  }

  private onNotification(method: string, params: Record<string, unknown>): void {
    switch (method) {
      case 'event': {
        const chat = this.openChat(params.session_id);
        if (!chat) return;
        const event = params.event as EngineEvent;
        if (event.kind === 'turn.started') chat.optimistic = null;
        if (chat.transcript.apply(event)) this.emit();
        if (event.kind === 'tool.completed' || event.kind === 'tool.failed') this.watchJobs(chat, 300);
        return;
      }
      case 'approval/request': {
        const chat = this.openChat(params.session_id);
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
          args: (params.arguments as Record<string, unknown> | null) ?? undefined,
        });
        if (this.settings.notifyOnAsk) void this.attention(chat, `Needs approval: ${params.tool}`);
        this.emit();
        return;
      }
      case 'ask/question': {
        const chat = this.openChat(params.session_id);
        if (!chat) return;
        chat.questions.push({ id: Number(params.question_id), questions: (params.questions as Question['questions']) ?? [] });
        if (this.settings.notifyOnAsk) void this.attention(chat, 'The agent has a question');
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
      case 'session/mode': {
        // An approved plan ends plan mode; the picker follows the engine.
        const chat = this.openChat(params.session_id);
        if (!chat) return;
        chat.plan = params.plan === true;
        chat.mode = params.permission_mode === 'sandbox-only' ? 'default' : (params.permission_mode as PermissionMode);
        this.emit();
        return;
      }
      case 'session/model': {
        const chat = this.openChat(params.session_id);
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

  private markUnread(chat: Chat): void {
    const active = this.active();
    const seen = this.view === 'chat' && (active === chat || active?.side === chat.sessionId);
    if (chat.sessionId && !seen) this.setMeta(chat.sessionId, { unread: true });
  }

  private async attention(chat: Chat, text: string): Promise<void> {
    if (document.hasFocus()) return;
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
      // The engine counts events when a turn ends: a chat cut off in its first turn has a
      // title and no count.
      // A subagent's session ("<parent>-task-N") belongs to its parent chat.
      this.rows = rows.filter(
        (r) => (r.title || r.event_count > 2) && !/-task-\d+$/.test(r.session_id) && !this.meta[r.session_id]?.deleted,
      );
      this.archiveOld();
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

  /** Gives a chat that is known by its long first message a short name, once. */
  private async nameChat(chat: Chat): Promise<void> {
    const id = chat.sessionId;
    const first = cleanTitle(chat.transcript.title);
    if (!id || !this.settings.nameChats || chat.temporary || chat.transcript.title.length < 40 || chat.transcript.prompts().length !== 1) return;
    const { renamed, title, side } = this.meta[id] ?? {};
    if (renamed || side || title !== first) return;
    try {
      const engine = await this.ensureEngine(chat.project);
      const named = await engine.request<{ title: string | null }>('session/title', { session_id: id, model: chat.model || this.defaultRoute });
      // The user may have named it meanwhile.
      if (named.title && !this.meta[id]?.renamed && !this.meta[id]?.deleted) this.setMeta(id, { title: named.title });
    } catch {
      /* it keeps its first message as its name */
    }
  }

  /** Chats in which either side said `text`, with the words around it. */
  async searchChats(text: string): Promise<ChatMatch[]> {
    const { matches } = await this.cliJson<{ matches: ChatMatch[] }>(['search', `--text=${text}`], true);
    const seen = new Set<string>();
    return matches
      .map((m) => ({ ...m, session_id: chatOf(m.session_id) }))
      .filter((m) => !this.meta[m.session_id]?.deleted && !this.meta[m.session_id]?.temporary && !seen.has(m.session_id) && seen.add(m.session_id));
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
          const title = cleanTitle(String(first?.payload.typed ?? first?.payload.prompt ?? '')) || 'Untitled';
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

  /** A new chat with `text` in its box, for the user to finish and send. What was typed there stays. */
  startWith(text: string): void {
    this.newChat();
    const chat = this.active();
    if (chat && !chat.draft.startsWith(text.trim())) chat.draft = text + chat.draft;
    this.emit();
  }

  newChat(temporary = false): void {
    this.view = 'chat';
    const current = this.active();
    if (current && !current.sessionId && !current.busy && current.project === this.folder) {
      current.temporary = temporary;
      this.visit();
      this.emit();
      return;
    }
    const key = `new-${++chatCounter}`;
    const chat = new Chat(key, this.folder, this.settings);
    chat.temporary = temporary;
    this.chats.set(key, chat);
    this.activeChat = key;
    this.visit();
    this.emit();
  }

  /** Opens a new chat with `text` in its box, for the person to finish. */
  startChat(text: string): void {
    this.newChat();
    const chat = this.active();
    if (chat) chat.draft = text;
    this.emit();
  }

  async openSession(sessionId: string): Promise<void> {
    const existing = this.openChat(sessionId);
    if (existing) {
      this.show(existing);
      this.visit();
      this.emit();
      return;
    }
    const project = this.meta[sessionId]?.project ?? this.folder;
    if (!this.files.has(project)) void this.loadFiles(project);
    const chat = new Chat(sessionId, project, this.settings);
    chat.sessionId = sessionId;
    chat.modelSettings = this.meta[sessionId]?.modelSettings ?? {};
    chat.loading = true;
    this.chats.set(sessionId, chat);
    this.show(chat);
    this.visit();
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
    if (chat.worktree && !chat.sessionId) {
      const project = chat.project;
      chat.project = await addWorktree(project, joinPath(this.home!, '.ramharness', 'worktrees'), chat.optimistic?.text ?? '');
      chat.worktree = false;
      this.saveWorktrees({ ...this.worktrees, [chat.project]: project });
      void this.loadFiles(chat.project);
    }
    const engine = await this.ensureEngine(chat.project);
    if (chat.live && chat.sessionId) return engine;
    // The chat's own provider: the default one may have no key.
    const { provider } = splitRoute(chat.model || this.settings.defaultModel);
    const on = provider ? { provider } : {};
    if (!chat.sessionId) {
      const res = await engine.request<{ session_id: string }>('session/start', on);
      chat.sessionId = res.session_id;
      this.chats.delete(chat.key);
      this.chats.set(chat.key, chat);
      this.setMeta(res.session_id, { project: chat.project, ...(chat.temporary && { temporary: true }) });
      chat.onStarted?.(res.session_id);
      const now = Date.now();
      this.rows = [
        { session_id: res.session_id, status: 'open', event_count: 1, started_at_ms: now, updated_at_ms: now, session_dir: '' },
        ...this.rows,
      ];
    } else {
      try {
        await engine.request('session/resume', { session_id: chat.sessionId, ...on });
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
      await engine.request('session/model', { session_id: chat.sessionId, model: chat.model, confirm: true, ...this.aboutModel(chat.model) }).catch((e) =>
        this.toast(`Model: ${e.message}`, 'error'),
      );
    }
    if (Object.keys(chat.modelSettings).length) {
      // Kept with the chat, so opened again it answers as it did.
      if (chat.sessionId) this.setMeta(chat.sessionId, { modelSettings: chat.modelSettings });
      await this.sendModelSettings(chat, engine);
    }
    await engine.request('session/mode', modeParams(chat)).catch((e) => {
      chat.mode = this.settings.permissionMode;
      this.emit();
      this.toast(`Mode: ${e.message}`, 'error');
    });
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
      // Still set: the turn never started.
      if (chat.optimistic) {
        chat.transcript.nextImages = [];
        chat.transcript.pushUnsent(message, images.map((i) => i.dataUrl));
      }
      chat.optimistic = null;
      chat.transcript.running = false;
      chat.transcript.pushStatus(err instanceof Error ? err.message : String(err));
    } finally {
      chat.busy = false;
      chat.optimistic = null;
      this.keepArtifacts(chat);
      this.markUnread(chat);
      this.emit();
      await this.stopStale(chat.project);
      void this.refreshSessions();
      void this.nameChat(chat);
      if (this.settings.notifyOnDone) void this.attention(chat, 'Finished');
    }
    const next = chat.queue.shift();
    if (next) await this.send(chat, next.text, next.images);
  }

  /** Sends a message that did not reach the engine again. */
  async sendAgain(chat: Chat, item: { id: string; text: string; images?: string[] }): Promise<void> {
    chat.transcript.dropUnsent(item.id);
    await this.send(chat, item.text, (item.images ?? []).map((dataUrl) => ({ name: 'image', dataUrl })));
  }

  // ---- versions and side chats ----------------------------------------------
  /** A new chat that starts as `chat` was before event `beforeSeq`, or as it is now. */
  private async fork(chat: Chat, beforeSeq?: number): Promise<Chat> {
    const engine = await this.ensureEngine(chat.project);
    const { session_id } = await engine.request<{ session_id: string }>('session/fork', {
      session_id: chat.sessionId,
      ...(beforeSeq === undefined ? {} : { before_seq: beforeSeq }),
    });
    const copy = new Chat(session_id, chat.project, this.settings);
    Object.assign(copy, { sessionId: session_id, temporary: chat.temporary, model: chat.model, modelSettings: chat.modelSettings, plan: chat.plan, mode: chat.mode, allowed: new Set(chat.allowed) });
    await this.catchUp(copy, engine);
    copy.transcript.running = false;
    this.chats.set(copy.key, copy);
    return copy;
  }

  /** Opens a second chat that starts as this one is now. The two then go their own ways. */
  async duplicate(sessionId: string): Promise<void> {
    try {
      if (!this.openChat(sessionId)) await this.openSession(sessionId);
      const chat = this.openChat(sessionId)!;
      const copy = await this.fork(chat);
      copy.temporary = false;
      this.setMeta(copy.sessionId!, { title: `${this.chatTitle(chat)} (copy)`, renamed: true, project: chat.project, modelSettings: chat.modelSettings });
      this.show(copy);
      this.visit();
      await this.refreshSessions();
    } catch (e) {
      this.toast(`Could not copy the chat: ${(e as Error).message}`, 'error');
    }
  }

  /** Sends message number `turn` again, with other words or the same, as a new version of the
   * chat. The old one is kept. `checkpoint` puts the files back to how they were before it. */
  async resend(chat: Chat, turn: number, text: string, checkpoint?: string): Promise<void> {
    const item = chat.transcript.prompts()[turn];
    if (!chat.sessionId || chat.busy || item?.seq === undefined) return;
    try {
      if (checkpoint) await this.rewind(chat, checkpoint);
      const next = await this.fork(chat, item.seq);
      const { title, renamed, pinned, project, modelSettings } = this.meta[chat.sessionId] ?? {};
      this.setMeta(next.sessionId!, {
        title, renamed, project, modelSettings, pinned, temporary: chat.temporary || undefined,
        // A temporary chat keeps only its latest version.
        branch: chat.temporary ? undefined : branchAt(this.meta, chat.sessionId, turn, Date.now()),
      });
      this.setMeta(root(this.meta, next.sessionId!), { shown: next.sessionId! });
      this.show(next);
      this.visit();
      await this.send(next, text, (item.images ?? []).map((dataUrl) => ({ name: 'image', dataUrl })));
    } catch (e) {
      this.toast(`Could not send it again: ${(e as Error).message}`, 'error');
    }
  }

  /** Shows another version of the chat, and lists that one from now on. */
  async showVersion(chat: Chat, sessionId: string): Promise<void> {
    const { title, renamed, pinned } = this.meta[chat.sessionId!] ?? {};
    this.setMeta(sessionId, { title, renamed, pinned });
    this.setMeta(root(this.meta, sessionId), { shown: sessionId });
    await this.openSession(sessionId);
  }

  /** The side chat open beside `chat`. */
  sideOf(chat: Chat): Chat | undefined {
    return chat.side ? this.openChat(chat.side) : undefined;
  }

  /** Asks something on the side: a copy of the chat that only looks and answers, so the chat
   * itself never hears of it. Works while a turn runs. */
  async askAside(chat: Chat, text = ''): Promise<void> {
    if (!chat.sessionId) return this.toast('Start the chat first, then ask on the side.');
    this.showPanel('side');
    let side = this.sideOf(chat);
    try {
      if (!side) {
        side = await this.fork(chat);
        side.temporary = false;
        side.mode = 'read-only';
        side.plan = false;
        side.from = side.transcript.items.length;
        this.setMeta(side.sessionId!, { side: chat.sessionId, project: chat.project, title: cleanTitle(text) });
        chat.side = side.sessionId;
        this.emit();
      }
      if (text) await this.send(side, text);
    } catch (e) {
      this.toast(`Could not open a side chat: ${(e as Error).message}`, 'error');
    }
  }

  /** Throws the side chat away. */
  async closeSide(chat: Chat): Promise<void> {
    const id = chat.side;
    chat.side = null;
    if (id) await this.deleteOne(id);
    this.emit();
  }

  /** Turns a side chat into a chat of its own. */
  keepSide(chat: Chat): void {
    const side = this.sideOf(chat);
    chat.side = null;
    if (!side) return;
    side.from = 0;
    this.setMeta(side.sessionId!, { side: undefined, title: cleanTitle(side.transcript.prompts().at(-1)?.text ?? '') });
    this.rightPanel = null;
    this.show(side);
    this.visit();
    this.emit();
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
    chat.approvals = [];
    chat.questions = [];
    this.emit();
    if (!chat.sessionId || !chat.busy) return;
    const engine = this.engines.get(chat.project);
    await engine?.request('session/cancel', { session_id: chat.sessionId }).catch(() => undefined);
  }

  /** The teammates the chat's agent started, if any. */
  async team(chat: Chat): Promise<{ name: string; agent_type?: string | null; working: boolean }[]> {
    const engine = this.engines.get(chat.project);
    if (!engine || !chat.sessionId) return [];
    return engine.request<{ members: [] }>('team/list', { session_id: chat.sessionId }).then((r) => r.members, () => []);
  }

  async writeToMate(chat: Chat, to: string, message: string): Promise<boolean> {
    const sent = this.engines.get(chat.project)?.request('team/message', { session_id: chat.sessionId, to, message });
    return sent ? sent.then(() => true, (e) => (this.toast(String(e), 'error'), false)) : false;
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

  /** What the engine cannot find out by itself about a model. */
  private aboutModel(route: string): { vision?: boolean; context_window?: number } {
    const info = this.modelInfo(route);
    return {
      ...(typeof info?.vision === 'boolean' ? { vision: info.vision } : {}),
      ...(info?.context_window ? { context_window: info.context_window } : {}),
    };
  }

  async setModel(chat: Chat, route: string): Promise<void> {
    chat.model = route;
    chat.modelSettings = settingsOn(route, this.settings.tuning, chat.modelSettings, this.settingsFor(route).find((x) => x.name === 'effort')?.choices);
    chat.transcript.ignored = [];
    this.settings = { ...this.settings, lastModel: route };
    saveSettings(this.settings);
    if (chat.sessionId) this.setMeta(chat.sessionId, { modelSettings: chat.modelSettings });
    this.emit();
    if (chat.live && chat.sessionId) {
      const engine = this.engines.get(chat.project);
      try {
        await engine?.request('session/model', { session_id: chat.sessionId, model: route, confirm: true, ...this.aboutModel(route) });
        await this.sendModelSettings(chat, engine);
        this.toast(chat.busy ? `${modelName(route)} answers from the next turn.` : `Now using ${modelName(route)}.`, 'ok');
      } catch (e) {
        this.toast(`Could not switch model: ${(e as Error).message}`, 'error');
      }
    }
  }

  private async sendModelSettings(chat: Chat, engine: Engine | undefined): Promise<void> {
    await engine?.request('session/settings', { ...chat.modelSettings, session_id: chat.sessionId }).catch((e) =>
      this.toast(`The model settings were not taken: ${(e as Error).message}`, 'error'),
    );
  }

  /** Changes how the model answers, from its next step. */
  async setModelSettings(chat: Chat, patch: ModelSettings): Promise<void> {
    chat.modelSettings = patched(chat.modelSettings, patch);
    chat.transcript.ignored = [];
    // The model keeps them: new chats with it start where this one was left.
    this.settings = { ...this.settings, tuning: { ...this.settings.tuning, [chat.model || this.defaultRoute]: chat.modelSettings } };
    saveSettings(this.settings);
    if (chat.sessionId) this.setMeta(chat.sessionId, { modelSettings: chat.modelSettings });
    this.emit();
    if (chat.live && chat.sessionId) await this.sendModelSettings(chat, this.engines.get(chat.project));
  }

  async setMode(chat: Chat, patch: { plan?: boolean; mode?: PermissionMode }): Promise<void> {
    const before = { plan: chat.plan, mode: chat.mode };
    if (patch.plan !== undefined) chat.plan = patch.plan;
    if (patch.mode !== undefined) chat.mode = patch.mode;
    this.emit();
    if (chat.live && chat.sessionId) {
      try {
        await this.engines.get(chat.project)?.request('session/mode', modeParams(chat));
        // Full access answers what the agent is already waiting to be allowed.
        if (patch.mode === 'danger-full-access') for (const a of [...chat.approvals]) void this.resolveApproval(chat, a.id, true);
      } catch (e) {
        // The picker must show the mode the chat really has.
        Object.assign(chat, before);
        this.emit();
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

  /** The chats ticked in the sidebar; null while it is not choosing. */
  picked: Set<string> | null = null;
  pick(sessionId?: string): void {
    const next = new Set(this.picked);
    if (sessionId && !next.delete(sessionId)) next.add(sessionId);
    this.picked = next;
    this.emit();
  }
  endPick(): void {
    this.picked = null;
    this.emit();
  }

  /** Chats nobody wrote in for the days the user chose. One brought back by hand stays. */
  private archiveOld(): void {
    const { archiveAfter } = this.settings;
    if (!archiveAfter) return;
    const before = Date.now() - archiveAfter * 86_400_000;
    for (const r of this.rows) {
      const meta = this.meta[r.session_id];
      if (!meta?.project || meta.archived !== undefined || meta.pinned || r.updated_at_ms >= before || this.openChat(r.session_id)) continue;
      this.setMeta(r.session_id, { archived: true });
    }
  }

  archive(sessionId: string, archived: boolean): void {
    this.setMeta(sessionId, { archived, pinned: false });
    if (archived && this.active()?.sessionId === sessionId) this.newChat();
  }

  /** Deletes a chat with its other versions and side chats. */
  async deleteSession(sessionId: string): Promise<void> {
    const folder = this.meta[sessionId]?.project;
    await Promise.all(family(this.meta, sessionId).map((id) => this.deleteOne(id)));
    if (folder && this.worktrees[folder]) await this.dropWorktree(folder);
  }

  /** Removes a chat's worktree once no chat uses it, unless work in it would be lost. */
  private async dropWorktree(folder: string): Promise<void> {
    if (Object.values(this.meta).some((m) => m.project === folder && !m.deleted)) return;
    const engine = this.engines.get(folder);
    this.engines.delete(folder);
    await engine?.stop();
    try {
      await removeWorktree(this.homeOf(folder), folder);
      const { [folder]: _, ...rest } = this.worktrees;
      this.saveWorktrees(rest);
    } catch {
      this.toast(`The chat's worktree has work in it, so it was kept: ${folder}`);
    }
  }

  private async deleteOne(sessionId: string): Promise<void> {
    const chat = this.openChat(sessionId);
    if (chat?.live) {
      await this.engines.get(chat.project)?.request('session/end', { session_id: sessionId }).catch(() => undefined);
    }
    if (chat) this.chats.delete(chat.key);
    this.setMeta(sessionId, { deleted: true });
    for (const e of this.library) if (e.sessionId === sessionId) void stills.drop(libraryKey(e));
    this.saveLibrary(this.library.filter((e) => e.sessionId !== sessionId));
    this.rows = this.rows.filter((s) => s.session_id !== sessionId);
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
    const tab = ADDON_TABS.find((t) => t === page);
    if (tab) {
      this.addon = tab;
      this.settingsPage = null;
      this.setView('plugins');
      return;
    }
    this.settingsPage = page;
    this.paletteOpen = false;
    this.emit();
  }
  findOpen = false;
  setFind(open: boolean): void {
    this.findOpen = open;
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

  /** Runs an engine command that prints JSON; `anywhere` is for one that does not look at a folder. */
  async cliJson<T>(args: string[], anywhere = false, project = this.activeProject): Promise<T> {
    const ws = anywhere ? null : project;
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

export const store = new Store();

export function useStore(): Store {
  useSyncExternalStore(store.subscribe, () => store.version);
  return store;
}
