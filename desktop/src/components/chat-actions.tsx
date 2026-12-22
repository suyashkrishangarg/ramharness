// What can be done with a project folder or a chat, shared by the sidebar, the chat's title,
// the composer and the search box.

import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { openPath } from '@tauri-apps/plugin-opener';
import { native } from '../lib/bridge';
import { type Chat, store } from '../lib/store';
import { confirmAction, copyText } from './common';
import * as Icon from './icons';
import type { MenuEntry } from './Menu';

export async function pickProject(): Promise<void> {
  const dir = await openDialog({ directory: true, title: 'Open a project folder' });
  if (typeof dir === 'string') store.addProject(dir);
}

/** The folders to work in, with one more to open. */
/** The end of a path, which says the most: "…\\projects\\shop". */
export function shortPath(path: string, most = 38): string {
  if (path.length <= most) return path;
  const sep = path.includes('\\') ? '\\' : '/';
  const parts = path.split(sep);
  let end = parts.pop()!;
  while (parts.length && end.length + parts[parts.length - 1].length + 3 <= most) end = `${parts.pop()}${sep}${end}`;
  return `…${sep}${end}`;
}

export function projectEntries(chat: Chat): MenuEntry[] {
  const list = store.projects.map((p) => ({
    label: p.name,
    desc: shortPath(p.path),
    icon: Icon.Folder,
    on: store.activeProject === p.path,
    run: () => store.selectProject(p.path),
  }));
  return [
    { label: 'No folder', desc: 'Just chat; files it makes go in your ramharness folder', icon: Icon.Comment, on: !store.activeProject, run: () => store.selectProject(null) },
    ...(list.length ? [{ heading: 'Folders' }, ...list] : []),
    'line',
    ...(store.repos.has(chat.project)
      ? [{
          label: 'Work in a new worktree',
          desc: 'A second copy from the last commit, on its own branch',
          icon: Icon.Branch,
          on: chat.worktree,
          run: () => {
            chat.worktree = !chat.worktree;
            store.emit();
          },
        }]
      : []),
    { label: 'Open a folder…', icon: Icon.Plus, kbd: store.keysFor('open'), run: () => void pickProject() },
  ];
}

export function exportMarkdown(chat: Chat): string {
  const lines: string[] = [`# ${store.chatTitle(chat) || 'Chat'}`, ''];
  for (const it of chat.transcript.items) {
    if (it.kind === 'user') lines.push('## You', '', it.text, '');
    else if (it.kind === 'assistant' && it.text) lines.push('## ramharness', '', it.text, '');
    else if (it.kind === 'tool') lines.push(`> ${it.tool} ${it.summary} (${it.status})`, '');
  }
  return lines.join('\n');
}

export async function exportChat(chat: Chat): Promise<void> {
  const path = await saveDialog({ defaultPath: 'chat.md', filters: [{ name: 'Markdown', extensions: ['md'] }] });
  if (!path) return;
  await native.writeText(path, exportMarkdown(chat));
  store.toast('Saved', 'ok');
}

/** Rename, pin, archive, delete: the same for a row in the list and the open chat's title. */
export function chatEntries(id: string, rename: () => void, open?: Chat): (MenuEntry | false)[] {
  const meta = store.meta[id];
  return [
    { label: 'Rename', icon: Icon.Pencil, run: rename },
    { label: meta?.pinned ? 'Unpin' : 'Pin', icon: Icon.Pin, run: () => store.setMeta(id, { pinned: !meta?.pinned }) },
    !open && { label: meta?.unread ? 'Mark as read' : 'Mark as unread', icon: Icon.Dot, run: () => store.setMeta(id, { unread: !meta?.unread }) },
    { label: 'Duplicate', desc: open && 'Go two ways from here', icon: Icon.Copy, disabled: open?.busy, run: () => void store.duplicate(id) },
    { label: meta?.archived ? 'Bring back from the archive' : 'Archive', icon: Icon.Archive, run: () => store.archive(id, !meta?.archived) },
    !!open && 'line',
    !!open && { label: 'Save as Markdown…', icon: Icon.Download, run: () => void exportChat(open) },
    !!open && { label: 'Print or save as PDF…', icon: Icon.Printer, run: () => window.print() },
    !!open && { label: 'Copy chat id', icon: Icon.Copy, run: () => void copyText(id).then(() => store.toast('Copied', 'ok')) },
    !!open?.project && !!store.editors[0] && { label: `Open in ${store.editors[0][1]}`, icon: Icon.External, run: () => void store.openInEditor(open.project) },
    !!open?.project && { label: 'Open the folder', icon: Icon.Folder, run: () => void openPath(open.project) },
    'line',
    {
      label: 'Delete…',
      icon: Icon.Trash,
      danger: true,
      run: () => {
        void confirmAction('Delete this chat? Its history is removed from disk.', 'Delete', true).then((ok) => {
          if (ok) void store.deleteSession(id);
        });
      },
    },
  ];
}
