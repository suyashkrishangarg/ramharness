// What the extension reads from the editor, and the diffs it opens in it.

import * as vscode from 'vscode';
import { ToolChange } from './transcript';

const DIFF_SCHEME = 'ramharness-diff';
const MAX_SELECTION_CHARS = 12000;

/** Both sides of a change the agent made, as read-only documents. */
export class Diffs implements vscode.TextDocumentContentProvider {
  private readonly docs = new Map<string, string>();
  private readonly emitter = new vscode.EventEmitter<vscode.Uri>();
  readonly onDidChange = this.emitter.event;

  private set(uri: vscode.Uri, content: string): void {
    this.docs.set(uri.toString(), content);
    this.emitter.fire(uri);
  }

  clear(): void {
    this.docs.clear();
  }

  register(): vscode.Disposable {
    return vscode.workspace.registerTextDocumentContentProvider(DIFF_SCHEME, this);
  }

  private put(id: string, side: string, content: string): vscode.Uri {
    const uri = vscode.Uri.parse(`${DIFF_SCHEME}:/${encodeURIComponent(id)}/${side}`);
    this.set(uri, content);
    return uri;
  }

  async open(id: string, change: ToolChange): Promise<void> {
    if (change.kind === 'patch') {
      const doc = await vscode.workspace.openTextDocument(this.put(id, 'patch.diff', change.patch));
      await vscode.window.showTextDocument(doc, { preview: true });
      return;
    }
    const path = encodeURIComponent(change.path);
    const [was, is] = change.kind === 'edit' ? [change.oldString, change.newString] : ['', change.content];
    await vscode.commands.executeCommand('vscode.diff', this.put(id, `before/${path}`, was), this.put(id, `after/${path}`, is), `${change.path} (ramharness)`);
  }

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.docs.get(uri.toString()) ?? '';
  }
}

/** The open file and the selection, for the message and for the chip above it. */
export function activeContextBlock(): { label: string; block: string } | undefined {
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
