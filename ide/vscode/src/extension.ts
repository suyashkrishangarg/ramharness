// What VS Code calls: the chat view, the commands and the check for a newer release.

import * as vscode from 'vscode';
import { ChatView } from './chatView';
import { Diffs } from './editor';
import { REPO_URL, downloadVsix, due, isNewer, latestTag } from './updates';

export function activate(context: vscode.ExtensionContext): void {
  const diffs = new Diffs();
  const view = new ChatView(context, diffs);
  context.subscriptions.push(
    diffs.register(),
    vscode.window.registerWebviewViewProvider('ramharness.chat', view, {
      webviewOptions: { retainContextWhenHidden: true },
    }),
    vscode.window.onDidChangeActiveTextEditor(() => view.pushContext()),
    vscode.window.onDidChangeTextEditorSelection(() => view.pushContext()),
    vscode.commands.registerCommand('ramharness.newSession', () => view.restart()),
    vscode.commands.registerCommand('ramharness.cancel', () => view.cancel()),
    vscode.commands.registerCommand('ramharness.pastChats', () => view.pickChat()),
    vscode.commands.registerCommand('ramharness.pickModel', () => view.pickModel()),
    vscode.commands.registerCommand('ramharness.addKey', () => view.addKey()),
    vscode.commands.registerCommand('ramharness.pickMode', () => view.pickMode()),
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
