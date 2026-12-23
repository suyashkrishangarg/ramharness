// The chat panel: it runs a session, passes what the page asks for to it, and shows the pickers.
// The session logic is in session.ts, the page in media/.

import * as vscode from 'vscode';
import { Command, Provider, addKey, commands, keyProviders, models } from './cli';
import { Diffs, activeContextBlock } from './editor';
import { AgentSession, Approval, Question } from './session';
import { Item, verb } from './transcript';

interface Mode {
  id: string;
  label: string;
  detail: string;
  icon: string;
}

/** `plan` is not a permission mode: the agent looks around and proposes, then asks to start. */
const MODES: Mode[] = [
  { id: 'plan', label: 'Plan first', detail: 'Looks around and writes a plan. Changes nothing until you say start.', icon: 'checklist' },
  { id: 'read-only', label: 'Read only', detail: 'Looks around and answers. Changes nothing.', icon: 'eye' },
  { id: 'workspace-write', label: 'Edit project', detail: 'Changes files in this folder, and asks before commands.', icon: 'edit' },
  { id: 'danger-full-access', label: 'Full access', detail: 'Anything on this computer, without asking. No sandbox.', icon: 'zap' },
  { id: '', label: 'Sandbox only', detail: 'Never asks. The sandbox keeps it in this folder.', icon: 'shield' },
];

/** A chat to go back to. The engine keeps the chat itself; this folder keeps which ones are its. */
interface Past {
  id: string;
  title: string;
  at: number;
}

const PAST = 'ramharness.chats';
const EFFORT = 'ramharness.effort';
const KEEP = 50;

type FromPage =
  | { type: 'ready' | 'cancel' | 'model' | 'mode' | 'commands' }
  | { type: 'send'; text: string; attachContext?: boolean }
  | { type: 'diff'; callId: string }
  | { type: 'undo'; checkpoint: string }
  | { type: 'approve'; id: number; allow: boolean; always?: boolean }
  | { type: 'open'; id: string }
  | { type: 'files'; query: string };

/** The engine has nothing to answer with yet. */
const noModel = (error: unknown): boolean => /no model is set up|needs a key/.test(String(error));

export class ChatView implements vscode.WebviewViewProvider {
  private view?: vscode.WebviewView;
  private session?: AgentSession;
  private starting?: Promise<AgentSession>;
  /** The chat to go on with when the engine stopped by itself. */
  private lost?: string;
  private plan = false;
  private approvals: Approval[] = [];
  /** Tools allowed for the rest of this chat. */
  private readonly allowed = new Set<string>();
  private providers?: Provider[];
  private drawing?: NodeJS.Timeout;
  private readonly output = vscode.window.createOutputChannel('ramharness');

  constructor(
    private readonly context: vscode.ExtensionContext,
    private readonly diffs: Diffs,
  ) {}

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    view.webview.options = { enableScripts: true };
    view.webview.html = this.html(view.webview);
    view.webview.onDidReceiveMessage((message: FromPage) => this.receive(message).catch((error) => this.showError(error)));
  }

  private async receive(message: FromPage): Promise<void> {
    switch (message.type) {
      case 'ready':
        this.draw();
        this.pushContext();
        return;
      case 'send': {
        const block = message.attachContext ? activeContextBlock()?.block : undefined;
        let session: AgentSession;
        try {
          session = await this.ensure();
        } catch (error) {
          if (noModel(error)) {
            this.post({ type: 'status', text: 'Choose a model and your message is sent.' });
            if (await this.pickModel()) return this.receive(message);
          }
          this.post({ type: 'unsent', text: message.text });
          throw error;
        }
        this.remember(session.sessionId, message.text);
        await session.send((block ?? '') + message.text);
        return;
      }
      case 'cancel':
        return this.cancel();
      case 'diff': {
        const change =
          this.approvals.find((a) => `approval-${a.id}` === message.callId)?.change ??
          this.session?.items.find((it): it is Extract<Item, { kind: 'tool' }> => it.kind === 'tool' && it.callId === message.callId)?.change;
        if (change) await this.diffs.open(message.callId, change);
        return;
      }
      case 'undo':
        return this.undo(message.checkpoint);
      case 'approve':
        return this.resolve(message.id, message.allow, message.always);
      case 'open':
        return this.openChat(message.id);
      case 'model':
        return void (await this.pickModel());
      case 'mode':
        return this.pickMode();
      case 'commands':
        this.post({ type: 'commands', commands: await this.commands() });
        return;
      case 'files': {
        const like = message.query.replace(/[[\]{}*?]/g, '');
        const found = await vscode.workspace.findFiles(`**/*${like}*`, '**/{node_modules,.git,target,dist,out,.venv,__pycache__}/**', 40);
        const files = found.map((uri) => vscode.workspace.asRelativePath(uri, false)).sort((a, b) => a.length - b.length);
        this.post({ type: 'files', query: message.query, files: files.slice(0, 12) });
      }
    }
  }

  // ---- the chat ----------------------------------------------------------

  /** Starts over with an empty chat. */
  async restart(): Promise<void> {
    await this.close();
    this.draw();
  }

  private async close(): Promise<void> {
    const session = this.session;
    this.session = undefined;
    this.starting = undefined;
    this.lost = undefined;
    this.plan = false;
    this.approvals = [];
    this.allowed.clear();
    this.diffs.clear();
    await session?.dispose();
  }

  async openChat(id: string): Promise<void> {
    if (id === this.session?.sessionId) return;
    await this.close();
    this.lost = id;
    await this.ensure();
    this.draw();
  }

  async pickChat(): Promise<void> {
    const past = this.past();
    if (!past.length) {
      void vscode.window.showInformationMessage('ramharness: no chats in this folder yet.');
      return;
    }
    const picked = await vscode.window.showQuickPick(
      past.map((chat) => ({ label: chat.title, description: ago(chat.at), id: chat.id })),
      { title: 'Past chats', placeHolder: 'Go on with a chat in this folder', matchOnDescription: true },
    );
    if (!picked) return;
    await vscode.commands.executeCommand('ramharness.chat.focus');
    await this.openChat(picked.id).catch((error) => this.showError(error));
  }

  private past(): Past[] {
    return this.context.workspaceState.get<Past[]>(PAST, []);
  }

  private remember(id: string, text: string): void {
    const past = this.past();
    const known = past.find((chat) => chat.id === id);
    const title = known?.title ?? text.replace(/\s+/g, ' ').trim().slice(0, 80);
    void this.context.workspaceState.update(PAST, [{ id, title, at: Date.now() }, ...past.filter((chat) => chat.id !== id)].slice(0, KEEP));
  }

  async cancel(): Promise<void> {
    await this.session?.cancel();
  }

  dispose(): Promise<void> | undefined {
    return this.session?.dispose();
  }

  /** Asks, then restores the files a turn changed to how they were before it. */
  private async undo(checkpoint: string): Promise<void> {
    if (!this.session) return;
    const choice = await vscode.window.showWarningMessage(
      'Undo this turn? The files it changed go back to how they were before it.',
      { modal: true, detail: 'Shell commands the turn ran cannot be undone.' },
      'Undo changes',
    );
    if (choice !== 'Undo changes') return;
    const out = await this.session.undo(checkpoint);
    if (out) this.output.appendLine(out);
    void vscode.window.showInformationMessage("ramharness: the turn's file changes were undone.");
  }

  // ---- the engine --------------------------------------------------------

  private get config(): vscode.WorkspaceConfiguration {
    return vscode.workspace.getConfiguration('ramharness');
  }

  private get exe(): string {
    return this.config.get<string>('path') || 'ramharness';
  }

  private folder(): string {
    const folder = vscode.workspace.workspaceFolders?.[0];
    if (!folder) throw new Error('Open a folder first: ramharness works in a folder.');
    return folder.uri.fsPath;
  }

  /** Keeps a choice where the user keeps theirs: this folder's settings when it is set there. */
  private async save(name: string, value: string): Promise<void> {
    const here = this.config.inspect(name)?.workspaceValue !== undefined;
    await this.config.update(name, value, here ? vscode.ConfigurationTarget.Workspace : vscode.ConfigurationTarget.Global);
  }

  private ensure(): Promise<AgentSession> {
    if (this.session) return Promise.resolve(this.session);
    this.starting ??= this.create().catch((error) => {
      this.starting = undefined;
      throw error;
    });
    return this.starting;
  }

  private async create(): Promise<AgentSession> {
    const workspace = this.folder();
    const session = new AgentSession({
      command: this.exe,
      workspace,
      provider: this.config.get<string>('provider') || undefined,
      model: this.config.get<string>('model') || undefined,
      permissionMode: this.config.get<string>('permissionMode') || undefined,
      // VS Code asked the user when the folder was first opened.
      trusted: vscode.workspace.isTrusted,
      extraArgs: this.config.get<string[]>('extraArgs') ?? [],
    });
    session.on('changed', () => this.changed(session));
    session.on('log', (text: string) => this.output.append(text));
    session.on('approval', (approval: Approval) => this.approval(session, approval));
    session.on('question', (question: Question) => void this.ask(session, question));
    session.on('resolved', (id: number) => {
      this.approvals = this.approvals.filter((a) => a.id !== id);
      this.draw();
    });
    session.on('plan', (plan: boolean) => {
      this.plan = plan;
      this.draw();
    });
    session.on('exit', (code: number | null) => {
      if (this.session !== session) return;
      this.lost = session.sessionId;
      this.session = undefined;
      this.starting = undefined;
      this.approvals = [];
      this.post({ type: 'status', text: `The engine stopped (code ${code}). Your next message goes on with this chat.` });
    });
    await session.start(this.lost);
    this.lost = undefined;
    this.session = session;
    this.output.appendLine(`session ${session.sessionId} in ${workspace}`);
    if (this.plan) await session.setMode(this.config.get<string>('permissionMode') ?? '', true);
    const effort = this.context.globalState.get<string>(EFFORT);
    if (effort) await session.setEffort(effort).catch((error) => this.output.appendLine(`effort: ${error}`));
    return session;
  }

  // ---- what it asks ------------------------------------------------------

  private approval(session: AgentSession, approval: Approval): void {
    if (this.allowed.has(approval.shell ? 'shell' : approval.tool)) {
      void session.resolveApproval(approval.id, true).catch((error) => this.showError(error));
      return;
    }
    this.approvals.push(approval);
    this.draw();
    if (this.view?.visible) return;
    void vscode.window.showInformationMessage(`ramharness needs your answer: ${approval.purpose || approval.summary}`.slice(0, 200), 'Show').then((show) => {
      if (show) void vscode.commands.executeCommand('ramharness.chat.focus');
    });
  }

  private async resolve(id: number, allow: boolean, always = false): Promise<void> {
    const approval = this.approvals.find((a) => a.id === id);
    if (!approval || !this.session) return;
    const kind = (a: Approval) => (a.shell ? 'shell' : a.tool);
    if (allow && always) this.allowed.add(kind(approval));
    const answered = allow && always ? this.approvals.filter((a) => kind(a) === kind(approval)) : [approval];
    this.approvals = this.approvals.filter((a) => !answered.includes(a));
    this.draw();
    for (const a of answered) await this.session.resolveApproval(a.id, allow);
  }

  private async ask(session: AgentSession, question: Question): Promise<void> {
    const reply = (answers?: Record<string, string | string[]>) => session.answer(question.id, answers).catch((error) => this.showError(error));
    const answers: Record<string, string | string[]> = {};
    for (const q of question.questions) {
      const picks = q.options.map((option) => ({ label: option.label, detail: option.description }));
      const own = { label: '$(edit) Type my own answer', detail: undefined };
      const picked = await vscode.window.showQuickPick([...picks, own], {
        title: q.header ? `${q.header}: ${q.question}` : q.question,
        canPickMany: q.multiSelect ?? false,
        ignoreFocusOut: true,
      });
      if (picked === undefined) return reply();
      const chosen = Array.isArray(picked) ? picked : [picked];
      if (chosen.some((pick) => pick === own)) {
        const text = await vscode.window.showInputBox({ prompt: q.question, ignoreFocusOut: true });
        if (text === undefined) return reply();
        answers[q.question] = text;
      } else {
        answers[q.question] = q.multiSelect ? chosen.map((pick) => pick.label) : chosen[0].label;
      }
    }
    await reply(answers);
  }

  // ---- the pickers -------------------------------------------------------

  async pickMode(): Promise<void> {
    const now = this.plan ? 'plan' : (this.config.get<string>('permissionMode') ?? '');
    const picked = await vscode.window.showQuickPick(
      MODES.map((mode) => ({ label: `$(${mode.icon}) ${mode.label}`, description: mode.id === now ? 'in use' : '', detail: mode.detail, mode })),
      { title: 'What it may do' },
    );
    if (!picked) return;
    this.plan = picked.mode.id === 'plan';
    if (!this.plan) await this.save('permissionMode', picked.mode.id);
    await this.session?.setMode(this.config.get<string>('permissionMode') ?? '', this.plan);
    this.draw();
  }

  /** True when a model was chosen. */
  async pickModel(): Promise<boolean> {
    type Row = vscode.QuickPickItem & { route?: [string, string]; effort?: boolean; key?: boolean; plan?: boolean };
    const pick = vscode.window.createQuickPick<Row>();
    const provider = this.config.get<string>('provider') ?? '';
    const model = this.config.get<string>('model') ?? '';
    const rows = (providers: Provider[]): Row[] => {
      const list: Row[] = [];
      if (providers.find((p) => p.name === provider)?.settings?.some((s) => s.name === 'effort')) {
        list.push({ label: '$(lightbulb) Thinking effort', description: this.effortName(), effort: true });
      }
      for (const p of providers.filter((one) => one.models.length)) {
        list.push({ label: p.title ?? p.name, kind: vscode.QuickPickItemKind.Separator });
        for (const m of p.models) {
          const used = p.name === provider && m.id === model;
          list.push({ label: m.name ?? m.id, description: [m.name && m.name !== m.id ? m.id : '', used ? 'in use' : ''].filter(Boolean).join(' · '), route: [p.name, m.id] });
        }
      }
      list.push(
        { label: 'More models', kind: vscode.QuickPickItemKind.Separator },
        { label: '$(key) Add a provider key…', description: 'NVIDIA, Gemini, OpenAI, OpenRouter', key: true, alwaysShow: true },
      );
      if (!providers.some((p) => p.name === 'chatgpt')) {
        list.push({ label: '$(account) Sign in with ChatGPT…', description: 'use the plan you already pay for', plan: true, alwaysShow: true });
      }
      return list;
    };
    pick.title = 'Model';
    pick.placeholder = 'Search the models of every provider you have set up';
    pick.matchOnDescription = true;
    const fill = (providers: Provider[]) => {
      pick.items = rows(providers);
      pick.activeItems = pick.items.filter((row) => row.route?.[0] === provider && row.route[1] === model);
    };
    fill(this.providers ?? []);
    pick.busy = true;
    pick.show();
    void models(this.exe, this.folder())
      .then((found) => {
        this.providers = found;
        fill(found);
        if (!found.some((p) => p.models.length)) pick.placeholder = 'No models yet: choose where they come from';
      })
      .catch((error) => this.showError(error))
      .finally(() => (pick.busy = false));
    const row = await new Promise<Row | undefined>((done) => {
      pick.onDidAccept(() => done(pick.selectedItems[0]));
      pick.onDidHide(() => done(undefined));
    });
    pick.dispose();
    if (row?.key) return this.addKey();
    if (row?.effort) await this.pickEffort(provider);
    if (row?.plan) this.signIn();
    if (!row?.route) return false;
    const [name, id] = row.route;
    await this.session?.setModel(`${name}:${id}`);
    await this.save('provider', name);
    await this.save('model', id);
    this.draw();
    return true;
  }

  /** Asks for a provider's key and offers its models. */
  async addKey(): Promise<boolean> {
    const list = await keyProviders(this.exe, this.folder());
    const named: Record<string, string> = { nim: 'NVIDIA', gemini: 'Google Gemini', openai: 'OpenAI', openrouter: 'OpenRouter' };
    const picked = await vscode.window.showQuickPick(
      list
        .filter((k) => k.provider !== 'compatible')
        .map((k) => ({ label: named[k.provider] ?? k.provider, description: k.saved.length ? 'has a key' : '', name: k.provider })),
      { title: 'Whose key?' },
    );
    if (!picked) return false;
    const key = await vscode.window.showInputBox({
      title: `${picked.label} key`,
      prompt: "Kept in this computer's credential store. The ramharness terminal and app use it too.",
      password: true,
      ignoreFocusOut: true,
    });
    if (!key?.trim()) return false;
    await addKey(this.exe, picked.name, key.trim());
    this.providers = undefined;
    return this.pickModel();
  }

  /** The browser sign-in, in a terminal, where it says what happens. */
  private signIn(): void {
    const terminal = vscode.window.createTerminal({ name: 'ChatGPT sign-in', shellPath: this.exe, shellArgs: ['chatgpt', 'login'] });
    terminal.show();
  }

  private effortName(): string {
    return this.context.globalState.get<string>(EFFORT) || "The model's own";
  }

  private async pickEffort(provider: string): Promise<void> {
    const choices = this.providers?.find((p) => p.name === provider)?.settings?.find((s) => s.name === 'effort')?.choices ?? [];
    const own = "The model's own";
    const picked = await vscode.window.showQuickPick([own, ...choices], { title: 'Thinking effort', placeHolder: `Now: ${this.effortName()}` });
    if (!picked) return;
    const effort = picked === own ? '' : picked;
    await this.session?.setEffort(effort);
    await this.context.globalState.update(EFFORT, effort);
    this.draw();
  }

  private async commands(): Promise<Command[]> {
    return commands(this.exe, this.folder()).catch(() => []);
  }

  // ---- the page ----------------------------------------------------------

  pushContext(): void {
    this.post({ type: 'context', label: activeContextBlock()?.label ?? '', enabled: this.config.get<boolean>('attachActiveContext', true) });
  }

  private changed(session: AgentSession): void {
    if (!session.running) this.approvals = [];
    // A reply streams many times a second; the page needs it a few times.
    this.drawing ??= setTimeout(() => this.draw(), 50);
  }

  private draw(): void {
    clearTimeout(this.drawing);
    this.drawing = undefined;
    const mode = this.plan ? 'plan' : (this.config.get<string>('permissionMode') ?? '');
    const model = this.config.get<string>('model') || this.config.get<string>('provider');
    const waiting = this.approvals.length;
    if (this.view) this.view.badge = waiting ? { value: waiting, tooltip: 'Needs your answer' } : undefined;
    this.post({
      type: 'state',
      items: (this.session?.items ?? []).map((it) => (it.kind === 'tool' ? { ...it, verb: verb(it.tool, it.status) } : it)),
      activity: this.session?.activity ?? '',
      running: this.session?.running ?? false,
      approvals: this.approvals,
      model: model ? model.replace(/^.*\//, '') : 'Default model',
      modelTitle: [this.config.get<string>('provider'), model].filter(Boolean).join(': '),
      mode: MODES.find((m) => m.id === mode)?.label ?? mode,
      past: this.past().slice(0, 4).map((chat) => ({ ...chat, when: ago(chat.at) })),
    });
  }

  private post(message: unknown): void {
    void this.view?.webview.postMessage(message);
  }

  private showError(error: unknown): void {
    const missing = (error as NodeJS.ErrnoException)?.code === 'ENOENT';
    const text = missing
      ? `The engine was not found (${this.exe}). Install ramharness, or set its full path in ramharness.path.`
      : error instanceof Error ? error.message : String(error);
    this.output.appendLine(`error: ${text}`);
    if (noModel(error)) {
      this.post({ type: 'status', text: 'No model yet. Choose one under the message box.', error: true });
      return;
    }
    this.post({ type: 'status', text, error: true });
    if (!this.view?.visible || missing) {
      void vscode.window.showErrorMessage(`ramharness: ${text}`, ...(missing ? ['Get ramharness'] : [])).then((choice) => {
        if (choice) void vscode.env.openExternal(vscode.Uri.parse('https://www.ramyaai.tech'));
      });
    }
  }

  private html(webview: vscode.Webview): string {
    const media = (name: string) => webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', name));
    const nonce = Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2);
    const source = webview.cspSource;
    return `<!DOCTYPE html>
<html lang="en"><head><meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${source}; font-src ${source}; img-src ${source}; script-src 'nonce-${nonce}';">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>ramharness</title>
<link href="${media('chat.css')}" rel="stylesheet"></head>
<body data-mark="${media('mark-pixel.svg')}">
<main>
<div id="log" role="log" aria-live="polite" tabindex="0" aria-label="Chat"></div>
<div id="status" role="status"></div>
<div id="asks"></div>
<form id="form">
  <div id="menu" role="listbox" aria-label="Suggestions" hidden></div>
  <button id="attach" type="button" aria-pressed="true" hidden></button>
  <textarea id="input" rows="2" placeholder="Ask, or say what to change" aria-label="Message" aria-controls="menu"></textarea>
  <div class="row">
    <button id="mode" type="button" class="quiet" title="What it may do"></button>
    <button id="model" type="button" class="quiet"></button>
    <span class="grow"></span>
    <button id="stop" type="button" class="secondary" title="Stop (Esc)" hidden>Stop</button>
    <button id="send" type="submit" class="primary" title="Send (Enter)">Send</button>
  </div>
</form>
</main>
<script nonce="${nonce}" src="${media('markdown.js')}"></script>
<script nonce="${nonce}" src="${media('chat.js')}"></script>
</body></html>`;
  }
}

/** "just now", "5 min ago", "3 h ago", then the date. */
function ago(at: number): string {
  const minutes = Math.floor((Date.now() - at) / 60_000);
  if (minutes < 1) return 'just now';
  if (minutes < 60) return `${minutes} min ago`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)} h ago`;
  return new Date(at).toLocaleDateString(undefined, { day: 'numeric', month: 'short' });
}
