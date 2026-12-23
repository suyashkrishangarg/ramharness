// The VS Code side: a chat view in the activity bar, commands, and approvals and questions as
// native dialogs. The session logic is in session.ts.

import * as vscode from 'vscode';
import { AgentSession, Approval, Question } from './session';
import { Item } from './transcript';
import { REPO_URL, downloadVsix, due, isNewer, latestTag } from './updates';

const DIFF_SCHEME = 'ramharness-diff';
const MAX_SELECTION_CHARS = 12000;

class DiffContentProvider implements vscode.TextDocumentContentProvider {
  private readonly docs = new Map<string, string>();
  private readonly emitter = new vscode.EventEmitter<vscode.Uri>();
  readonly onDidChange = this.emitter.event;

  set(uri: vscode.Uri, content: string): void {
    this.docs.set(uri.toString(), content);
    this.emitter.fire(uri);
  }

  clear(): void {
    this.docs.clear();
  }

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.docs.get(uri.toString()) ?? '';
  }
}

function activeContextBlock(): { label: string; block: string } | undefined {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.uri.scheme !== 'file') return undefined;
  const rel = vscode.workspace.asRelativePath(editor.document.uri, false);
  const sel = editor.selection;
  if (!sel.isEmpty) {
    const startLine = sel.start.line + 1;
    const endLine = sel.end.line + 1;
    const raw = editor.document.getText(sel);
    const truncated = raw.length > MAX_SELECTION_CHARS ? raw.slice(0, MAX_SELECTION_CHARS) + '\n... (truncated)' : raw;
    const lang = editor.document.languageId || '';
    return {
      label: `${rel}:${startLine}-${endLine}`,
      block: `[Active editor context: ${rel} lines ${startLine}-${endLine}]\n\`\`\`${lang}\n${truncated}\n\`\`\`\n\n`,
    };
  }
  const line = sel.active.line + 1;
  return {
    label: `${rel}:${line}`,
    block: `[Active file: ${rel} (cursor line ${line})]\n\n`,
  };
}

class ChatView implements vscode.WebviewViewProvider {
  private view?: vscode.WebviewView;
  private session?: AgentSession;
  private starting?: Promise<AgentSession>;
  private readonly output = vscode.window.createOutputChannel('ramharness');

  constructor(
    private readonly context: vscode.ExtensionContext,
    private readonly diffs: DiffContentProvider,
  ) {}

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    view.webview.options = { enableScripts: true };
    view.webview.html = this.html(view.webview);
    view.webview.onDidReceiveMessage(async (message: { type: string; text?: string; callId?: string; checkpoint?: string; attachContext?: boolean }) => {
      try {
        if (message.type === 'send' && message.text) {
          const ctx = message.attachContext ? activeContextBlock() : undefined;
          const prompt = ctx ? ctx.block + message.text : message.text;
          await (await this.ensure()).send(prompt);
        }
        if (message.type === 'diff' && message.callId) await this.openDiff(message.callId);
        if (message.type === 'undo' && message.checkpoint) await this.undo(message.checkpoint);
        if (message.type === 'cancel') await this.session?.cancel();
        if (message.type === 'new') await this.restart();
        if (message.type === 'ready') {
          this.render();
          this.pushContext();
        }
      } catch (error) {
        this.showError(error);
      }
    });
  }

  /** Asks, then restores the files a turn changed to how they were before it. */
  async undo(checkpoint: string): Promise<void> {
    if (!this.session) return;
    const choice = await vscode.window.showWarningMessage(
      'Undo this turn? The files it changed go back to how they were before it.',
      { modal: true, detail: 'Shell commands the turn ran cannot be undone.' },
      'Undo changes',
    );
    if (choice !== 'Undo changes') return;
    const out = await this.session.undo(checkpoint);
    if (out) this.output.appendLine(out);
    void vscode.window.showInformationMessage('ramharness: the turn\'s file changes were undone.');
  }

  pushContext(): void {
    const config = vscode.workspace.getConfiguration('ramharness');
    const enabled = config.get<boolean>('attachActiveContext', true);
    const ctx = activeContextBlock();
    this.post({ type: 'context', label: ctx?.label ?? '', enabled });
  }

  async openDiff(callId: string): Promise<void> {
    const item = this.session?.items.find(
      (it): it is Extract<Item, { kind: 'tool' }> => it.kind === 'tool' && it.callId === callId,
    );
    const change = item?.change;
    if (!change) return;
    if (change.kind === 'edit') {
      const before = vscode.Uri.parse(`${DIFF_SCHEME}:/${encodeURIComponent(callId)}/before/${encodeURIComponent(change.path)}`);
      const after = vscode.Uri.parse(`${DIFF_SCHEME}:/${encodeURIComponent(callId)}/after/${encodeURIComponent(change.path)}`);
      this.diffs.set(before, change.oldString);
      this.diffs.set(after, change.newString);
      await vscode.commands.executeCommand('vscode.diff', before, after, `${change.path} (ramharness edit)`);
    } else if (change.kind === 'write') {
      const before = vscode.Uri.parse(`${DIFF_SCHEME}:/${encodeURIComponent(callId)}/before/${encodeURIComponent(change.path)}`);
      const after = vscode.Uri.parse(`${DIFF_SCHEME}:/${encodeURIComponent(callId)}/after/${encodeURIComponent(change.path)}`);
      this.diffs.set(before, '');
      this.diffs.set(after, change.content);
      await vscode.commands.executeCommand('vscode.diff', before, after, `${change.path} (ramharness write)`);
    } else if (change.kind === 'patch') {
      const uri = vscode.Uri.parse(`${DIFF_SCHEME}:/${encodeURIComponent(callId)}/patch.diff`);
      this.diffs.set(uri, change.patch);
      const doc = await vscode.workspace.openTextDocument(uri);
      await vscode.window.showTextDocument(doc, { preview: true });
    }
  }

  async restart(): Promise<void> {
    await this.session?.dispose();
    this.diffs.clear();
    this.session = undefined;
    this.starting = undefined;
    await this.ensure();
    this.render();
  }

  async cancel(): Promise<void> {
    await this.session?.cancel();
  }

  dispose(): Promise<void> | undefined {
    return this.session?.dispose();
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
    const folder = vscode.workspace.workspaceFolders?.[0];
    if (!folder) throw new Error('Open a folder first: ramharness works in a workspace.');
    const config = vscode.workspace.getConfiguration('ramharness');
    const session = new AgentSession({
      command: config.get<string>('path') || 'ramharness',
      workspace: folder.uri.fsPath,
      provider: config.get<string>('provider') || undefined,
      model: config.get<string>('model') || undefined,
      permissionMode: config.get<string>('permissionMode') || undefined,
      extraArgs: config.get<string[]>('extraArgs') ?? [],
    });
    session.on('changed', () => this.render());
    session.on('log', (text: string) => this.output.append(text));
    session.on('approval', (approval: Approval) => void this.approve(session, approval));
    session.on('question', (question: Question) => void this.ask(session, question));
    session.on('exit', (code: number | null) => {
      if (this.session === session) {
        this.session = undefined;
        this.starting = undefined;
        this.post({ type: 'status', text: `ramharness stopped (code ${code}). Send a message to start again.` });
      }
    });
    await session.start();
    this.session = session;
    this.output.appendLine(`session ${session.sessionId} in ${folder.uri.fsPath}`);
    return session;
  }

  private async approve(session: AgentSession, approval: Approval): Promise<void> {
    const choice = await vscode.window.showWarningMessage(
      `ramharness wants to run ${approval.tool}`,
      { modal: true, detail: [approval.purpose, approval.summary].filter(Boolean).join('\n\n') },
      'Allow',
      'Deny',
    );
    await session.resolveApproval(approval.id, choice === 'Allow').catch((error) => this.showError(error));
  }

  private async ask(session: AgentSession, question: Question): Promise<void> {
    const answers: Record<string, string | string[]> = {};
    for (const q of question.questions) {
      const picks = q.options.map((option) => ({ label: option.label, detail: option.description }));
      const own = { label: '$(edit) Type my own answer', detail: undefined };
      const picked = await vscode.window.showQuickPick([...picks, own], {
        title: q.header ? `${q.header}: ${q.question}` : q.question,
        canPickMany: q.multiSelect ?? false,
        ignoreFocusOut: true,
      });
      if (picked === undefined) {
        await session.answer(question.id, undefined).catch((error) => this.showError(error));
        return;
      }
      const chosen = Array.isArray(picked) ? picked : [picked];
      if (chosen.some((pick) => pick === own)) {
        const text = await vscode.window.showInputBox({ prompt: q.question, ignoreFocusOut: true });
        if (text === undefined) {
          await session.answer(question.id, undefined).catch((error) => this.showError(error));
          return;
        }
        answers[q.question] = text;
      } else {
        answers[q.question] = q.multiSelect ? chosen.map((pick) => pick.label) : chosen[0].label;
      }
    }
    await session.answer(question.id, answers).catch((error) => this.showError(error));
  }

  private render(): void {
    this.post({
      type: 'state',
      items: this.session?.items ?? [],
      activity: this.session?.activity ?? '',
      running: this.session?.running ?? false,
    });
  }

  private post(message: unknown): void {
    void this.view?.webview.postMessage(message);
  }

  private showError(error: unknown): void {
    const text = error instanceof Error ? error.message : String(error);
    this.output.appendLine(`error: ${text}`);
    this.post({ type: 'status', text });
    void vscode.window.showErrorMessage(`ramharness: ${text}`);
  }

  private html(webview: vscode.Webview): string {
    const script = webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', 'chat.js'));
    const markdown = webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', 'markdown.js'));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', 'chat.css'));
    const mark = webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', 'mark-pixel.svg'));
    const nonce = Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2);
    return `<!DOCTYPE html>
<html lang="en"><head><meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; font-src ${webview.cspSource}; img-src ${webview.cspSource}; script-src 'nonce-${nonce}';">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link href="${style}" rel="stylesheet"></head>
<body data-mark="${mark}">
<div id="log" role="log" aria-live="polite"></div>
<div id="status"></div>
<form id="form">
  <label id="context-row" class="context" hidden>
    <input id="attach" type="checkbox" checked>
    <span id="context-label"></span>
  </label>
  <textarea id="input" rows="3" placeholder="Ask ramharness. Enter sends; while it works, Enter steers it. Shift+Enter: new line, Esc: interrupt." aria-label="Message"></textarea>
  <div class="row">
    <button id="send" type="submit">Send</button>
    <button id="stop" type="button" class="secondary" hidden>Interrupt</button>
    <button id="new" type="button" class="secondary">New session</button>
  </div>
</form>
<script nonce="${nonce}" src="${markdown}"></script>
<script nonce="${nonce}" src="${script}"></script>
</body></html>`;
  }
}

export function activate(context: vscode.ExtensionContext): void {
  const diffs = new DiffContentProvider();
  const view = new ChatView(context, diffs);
  context.subscriptions.push(
    vscode.workspace.registerTextDocumentContentProvider(DIFF_SCHEME, diffs),
    vscode.window.registerWebviewViewProvider('ramharness.chat', view, {
      webviewOptions: { retainContextWhenHidden: true },
    }),
    vscode.window.onDidChangeActiveTextEditor(() => view.pushContext()),
    vscode.window.onDidChangeTextEditorSelection(() => view.pushContext()),
    vscode.commands.registerCommand('ramharness.newSession', () => view.restart()),
    vscode.commands.registerCommand('ramharness.cancel', () => view.cancel()),
    { dispose: () => view.dispose() },
    vscode.commands.registerCommand('ramharness.checkForUpdates', () => checkForUpdates(context, true)),
  );
  setTimeout(() => void checkForUpdates(context, false), 15_000);
}

const CHECKED_AT = 'ramharness.updateCheckedAt';
const SKIPPED = 'ramharness.skippedVersion';

/** Offers a newer release's .vsix: quietly once a day, or when asked. */
async function checkForUpdates(context: vscode.ExtensionContext, manual: boolean): Promise<void> {
  if (!manual) {
    if (!vscode.workspace.getConfiguration('ramharness').get<boolean>('checkForUpdates', true)) return;
    if (!due(context.globalState.get<number>(CHECKED_AT), Date.now())) return;
  }
  const current = String(context.extension.packageJSON.version ?? '0.0.0');
  let tag: string | null;
  try {
    tag = await latestTag();
    await context.globalState.update(CHECKED_AT, Date.now());
  } catch (error) {
    if (manual) void vscode.window.showWarningMessage(`ramharness: could not check for updates: ${error instanceof Error ? error.message : String(error)}`);
    return;
  }
  if (!tag || !isNewer(tag, current)) {
    if (manual) void vscode.window.showInformationMessage(`ramharness ${current} is the newest release.`);
    return;
  }
  const version = tag.replace(/^v/, '');
  if (!manual && context.globalState.get<string>(SKIPPED) === version) return;
  const choice = await vscode.window.showInformationMessage(
    `ramharness ${version} is out (this extension is ${current}).`,
    'Install',
    'Release notes',
    'Skip this version',
  );
  if (choice === 'Release notes') {
    void vscode.env.openExternal(vscode.Uri.parse(`${REPO_URL}/releases/tag/${tag}`));
  } else if (choice === 'Skip this version') {
    await context.globalState.update(SKIPPED, version);
  } else if (choice === 'Install') {
    try {
      const vsix = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title: `Downloading ramharness ${version}` },
        () => downloadVsix(`v${version}`),
      );
      const file = vscode.Uri.joinPath(context.globalStorageUri, vsix.name);
      await vscode.workspace.fs.createDirectory(context.globalStorageUri);
      await vscode.workspace.fs.writeFile(file, vsix.bytes);
      await vscode.commands.executeCommand('workbench.extensions.installExtension', file);
      const reload = await vscode.window.showInformationMessage(
        `ramharness ${version} is installed. Reload the window to use it. The engine updates on its own: run \`ramharness update\`, or update the desktop app.`,
        'Reload window',
      );
      if (reload) void vscode.commands.executeCommand('workbench.action.reloadWindow');
    } catch (error) {
      void vscode.window.showErrorMessage(`ramharness: the update failed: ${error instanceof Error ? error.message : String(error)}`);
    }
  }
}

export function deactivate(): void {}
