// The VS Code side: a chat view in the activity bar, commands, and approvals and questions as
// native dialogs. The session logic is in session.ts.

import * as vscode from 'vscode';
import { AgentSession, Approval, Question } from './session';

class ChatView implements vscode.WebviewViewProvider {
  private view?: vscode.WebviewView;
  private session?: AgentSession;
  private starting?: Promise<AgentSession>;
  private readonly output = vscode.window.createOutputChannel('ramharness');

  constructor(private readonly context: vscode.ExtensionContext) {}

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    view.webview.options = { enableScripts: true };
    view.webview.html = this.html(view.webview);
    view.webview.onDidReceiveMessage(async (message: { type: string; text?: string }) => {
      try {
        if (message.type === 'send' && message.text) await (await this.ensure()).send(message.text);
        if (message.type === 'cancel') await this.session?.cancel();
        if (message.type === 'new') await this.restart();
        if (message.type === 'ready') this.render();
      } catch (error) {
        this.showError(error);
      }
    });
  }

  async restart(): Promise<void> {
    await this.session?.dispose();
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
      { modal: true, detail: approval.summary },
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
    const style = webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', 'chat.css'));
    const nonce = Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2);
    return `<!DOCTYPE html>
<html lang="en"><head><meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}';">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link href="${style}" rel="stylesheet"></head>
<body>
<div id="log" role="log" aria-live="polite"></div>
<div id="status"></div>
<form id="form">
  <textarea id="input" rows="3" placeholder="Ask ramharness. Enter sends; while it works, Enter steers it. Shift+Enter: new line, Esc: interrupt." aria-label="Message"></textarea>
  <div class="row">
    <button id="send" type="submit">Send</button>
    <button id="stop" type="button" class="secondary" hidden>Interrupt</button>
    <button id="new" type="button" class="secondary">New session</button>
  </div>
</form>
<script nonce="${nonce}" src="${script}"></script>
</body></html>`;
  }
}

export function activate(context: vscode.ExtensionContext): void {
  const view = new ChatView(context);
  context.subscriptions.push(
    vscode.window.registerWebviewViewProvider('ramharness.chat', view, {
      webviewOptions: { retainContextWhenHidden: true },
    }),
    vscode.commands.registerCommand('ramharness.newSession', () => view.restart()),
    vscode.commands.registerCommand('ramharness.cancel', () => view.cancel()),
    { dispose: () => view.dispose() },
  );
}

export function deactivate(): void {}
