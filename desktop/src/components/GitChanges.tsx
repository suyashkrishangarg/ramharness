// Everything not committed yet, and what comes after: commit, push, pull request.

import { useCallback, useEffect, useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { withFiles } from '../lib/attach';
import * as git from '../lib/git';
import { type Chat, useStore } from '../lib/store';
import { diffStats } from '../lib/transcript';
import { Menu } from './Menu';
import { type DiffNotes, DiffView, confirmAction } from './common';
import * as Icon from './icons';

function File({ file, notes, onDiscard }: { file: git.FileChange; notes: DiffNotes; onDiscard: () => void }) {
  const change = { kind: 'patch' as const, patch: file.patch };
  const { add, del } = diffStats(change);
  const [open, setOpen] = useState(add + del <= 200);
  return (
    <div className="change-file">
      <div className="h">
        <button className="name" title={file.from ? `${file.from} → ${file.path}` : file.path} aria-expanded={open} onClick={() => setOpen(!open)}>
          <Icon.Chevron size={12} style={{ transform: open ? 'rotate(90deg)' : undefined }} />
          <span>{file.path}</span>
        </button>
        {file.state !== 'changed' && <span className={`state ${file.state}`}>{file.state}</span>}
        {add > 0 && <span className="stat-add">+{add}</span>}
        {del > 0 && <span className="stat-del">−{del}</span>}
        <button className="icon-btn sm" title={file.state === 'added' ? 'Delete this new file…' : 'Undo the changes to this file…'} onClick={onDiscard}>
          <Icon.Undo size={13} />
        </button>
      </div>
      {open && (file.patch ? <DiffView change={change} notes={notes} /> : <div className="empty-note">{file.from ? `Moved from ${file.from}.` : 'Nothing to show: not a text file, or too large.'}</div>)}
    </div>
  );
}

function PullLine({ pr, fix }: { pr: git.PullRequest; fix?: () => void }) {
  const checks = pr.failed ? `${pr.failed} failed` : pr.running ? `${pr.running} running` : pr.passed ? 'checks passed' : 'no checks';
  return (
    <div className="pull">
      <button title={pr.url} onClick={() => void openUrl(pr.url)}>
        <span className="t">#{pr.number} {pr.title}</span>
        <span className={`d ${pr.failed ? 'bad' : ''}`}>{pr.state} · {checks}</span>
        <Icon.External size={13} />
      </button>
      {pr.failed > 0 && fix && <button className="btn sm" title="Reads the failed checks' logs and lets the agent fix them" onClick={fix}>Fix</button>}
    </div>
  );
}

export function GitChanges({ chat, notes }: { chat: Chat; notes: (path: string) => DiffNotes }) {
  const s = useStore();
  const folder = chat.project;
  const trusted = s.isTrusted(folder);
  const [state, setState] = useState<git.GitState | null>();
  const [pr, setPr] = useState<git.PullRequest | null>(null);
  const [error, setError] = useState('');
  const [message, setMessage] = useState('');
  const [doing, setDoing] = useState('');

  const read = useCallback(async () => {
    if (!trusted) return;
    try {
      setState(await git.readGit(folder));
      setError('');
      setPr(await git.readPull(folder));
    } catch (e) {
      setError((e as Error).message ?? String(e));
    }
  }, [folder, trusted]);
  // Read again when a turn starts or ends, and when the user comes back from somewhere else.
  useEffect(() => void read(), [read, chat.busy]);
  useEffect(() => {
    const again = () => void read();
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  }, [read]);
  useEffect(() => {
    if (!pr?.running) return;
    const timer = setInterval(() => void git.readPull(folder).then(setPr), 20_000);
    return () => clearInterval(timer);
  }, [pr?.running, folder]);

  const act = async (what: string, work: () => Promise<string | void>) => {
    setDoing(what);
    try {
      const said = await work();
      if (said) s.toast(said, 'ok');
    } catch (e) {
      s.toast((e as Error).message ?? String(e), 'error');
    }
    setDoing('');
    await read();
  };

  if (!trusted) return <div className="empty-note">Trust this folder to see its Git changes here.</div>;
  if (error) return <div className="empty-note">{error}</div>;
  if (state === undefined) return <div className="empty-note">Reading the changes…</div>;
  if (!state) return <div className="empty-note">This folder is not in a Git repository.</div>;

  const { files, ahead, behind, name } = state;
  const canPush = !!name && (ahead > 0 || !state.upstream);
  const commit = (then = false) =>
    void act(then ? 'Committing and pushing…' : 'Committing…', async () => {
      await git.commitAll(folder, message.trim());
      setMessage('');
      if (then) await git.push(folder, state);
      return then ? 'Committed and pushed' : 'Committed';
    });
  const askToCommit = () => void s.send(chat, 'Commit the uncommitted changes. Look at them first, split them where they are about different things, and follow how this repository writes its commit messages. Do not push.');

  return (
    <>
      <div className="git-head">
        <Icon.Branch size={15} />
        <span className="path">{name || 'No branch'}</span>
        <span className="d">{[ahead && `${ahead} to push`, behind && `${behind} to pull`].filter(Boolean).join(' · ')}</span>
        <Menu
          title="More for this branch"
          className="icon-btn sm"
          align="end"
          width={250}
          items={() => [
            canPush && { label: state.upstream ? 'Push' : 'Push this new branch', icon: Icon.ArrowUp, run: () => void act('Pushing…', () => git.push(folder, state).then(() => 'Pushed')) },
            !pr && !!name && { label: 'Open a pull request', icon: Icon.Branch, run: () => void act('Opening a pull request…', async () => {
              if (canPush) await git.push(folder, state);
              await openUrl(await git.openPull(folder, false));
            }) },
            { label: 'Read the changes again', icon: Icon.Retry, run: () => void read() },
            { label: 'Ask for a review', desc: 'Looks for mistakes in these changes', icon: Icon.Eye, run: () => void s.send(chat, '/review') },
          ]}
        >
          <Icon.Dots size={16} />
        </Menu>
      </div>
      {pr && (
        <PullLine
          pr={pr}
          fix={doing || chat.busy ? undefined : () => void act('Reading the logs…', async () => {
            const text = await git.failedLogs(folder);
            void s.send(chat, withFiles('The checks of this pull request failed. Find out why from their logs and fix it. Run what you can here to be sure, and do not push.', [{ name: 'failed-checks.log', text }]));
          })}
        />
      )}
      {files.length === 0 && <div className="empty-note">Everything is committed.</div>}
      {files.map((f) => (
        <File
          key={f.path}
          file={f}
          notes={notes(f.path)}
          onDiscard={() => {
            const ask = f.state === 'added' ? `Delete ${f.path}? It was never committed, so it cannot be brought back.` : `Undo every change to ${f.path} since the last commit?`;
            void confirmAction(ask, f.state === 'added' ? 'Delete' : 'Undo', true).then((ok) => {
              if (ok) void act('Undoing…', () => git.discard(folder, f));
            });
          }}
        />
      ))}
      {files.length > 0 && (
        <div className="commit-box">
          <textarea rows={2} aria-label="Commit message" placeholder="What changed, and why" value={message} disabled={!!doing} onChange={(e) => setMessage(e.target.value)} />
          <div className="acts">
            <button className="btn sm ghost" disabled={!!doing || chat.busy} onClick={askToCommit}>Let the agent commit</button>
            <span className="grow">{doing}</span>
            {name && <button className="btn sm" disabled={!!doing || !message.trim()} onClick={() => commit(true)}>Commit and push</button>}
            <button className="btn sm primary" disabled={!!doing || !message.trim()} onClick={() => commit()}>Commit</button>
          </div>
        </div>
      )}
    </>
  );
}
