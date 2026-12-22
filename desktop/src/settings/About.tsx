// Version, updates and where chats are kept; and the list of keys.
import { useEffect, useState } from 'react';
import { openPath } from '@tauri-apps/plugin-opener';
import { getVersion } from '@tauri-apps/api/app';
import { keys } from '../lib/platform';
import { useStore } from '../lib/store';
import type { UpdateState } from '../lib/updater';
import { Row } from '../components/common';
import * as Icon from '../components/icons';
import { Page, Section } from './parts';

const SHORTCUTS: [string, string][] = [
  ['Ctrl+N', 'New chat'],
  ['Ctrl+Shift+I', 'New temporary chat'],
  ['Ctrl+K', 'Search chats and commands'],
  ['Ctrl+,', 'Settings'],
  ['Ctrl+B', 'Show or hide the sidebar'],
  ['Ctrl+O', 'Open a project folder'],
  ['Ctrl+J', 'Show or hide the panel'],
  ['Ctrl+`', 'Terminal'],
  ['Ctrl+F', 'Find in the chat'],
  ['Ctrl+Alt+Space', 'Ask something from any app'],
  ['Ctrl+;', 'Ask on the side'],
  ['Ctrl+Shift+E', 'Changes panel'],
  ['Ctrl+Shift+F', 'Files panel'],
  ['Ctrl+Plus / Ctrl+Minus / Ctrl+0', 'Larger, smaller, or usual size'],
  ['Ctrl+click on chats', 'Choose several to archive or delete'],
  ['Enter', 'Send (or steer a running turn)'],
  ['Shift+Enter', 'New line'],
  ['Shift+Tab', 'Toggle plan mode'],
  ['Esc', 'Stop the running turn'],
  ['↑ in an empty box', 'Recall your last message'],
  ['@', 'Mention a file'],
  ['/', 'Commands'],
  ['Alt+Y / Alt+N', 'Allow or deny an approval'],
];

export function Shortcuts() {
  return (
    <Page title="Keyboard" lead="Everything has a key.">
      <Section>
        {SHORTCUTS.map(([k, d]) => (
          <Row key={k} title={d}><span className="kbd" style={{ fontSize: 12 }}>{keys(k)}</span></Row>
        ))}
      </Section>
    </Page>
  );
}

function updateText(state: UpdateState): string {
  switch (state.phase) {
    case 'idle': return 'Checks quietly when the app starts.';
    case 'store': return 'The Microsoft Store keeps this app up to date.';
    case 'checking': return 'Checking…';
    case 'current': return 'You have the latest version.';
    case 'downloading': {
      const part = state.total ? ` (${Math.round((state.got / state.total) * 100)}%)` : '';
      return `Downloading version ${state.version}${part}…`;
    }
    case 'ready': return `Version ${state.version} is downloaded. Restart to install it.`;
    case 'installing': return `Installing version ${state.version}…`;
    case 'error': return `Could not check for updates: ${state.message}`;
  }
}

export function About() {
  const s = useStore();
  const [version, setVersion] = useState('');
  useEffect(() => {
    getVersion().then(setVersion).catch(() => setVersion(''));
  }, []);
  const u = s.updater.state;
  const busyCheck = u.phase === 'checking' || u.phase === 'downloading' || u.phase === 'installing';
  return (
    <Page title="About">
      <div style={{ display: 'flex', alignItems: 'center', gap: 18, margin: '10px 0 26px' }}>
        <div style={{ width: 72, height: 72, borderRadius: 'var(--r-xl)', background: 'var(--ink)', color: 'var(--on-ink)', display: 'grid', placeItems: 'center' }}>
          <Icon.Mark size={46} />
        </div>
        <div>
          <div style={{ font: '600 24px var(--pixel)' }}>ramharness</div>
          <div className="muted">Desktop {version || '(version unknown)'} · a model-agnostic coding agent</div>
        </div>
      </div>
      <Section>
        <Row title="Updates" desc={updateText(u)}>
          {u.phase === 'store' ? null : u.phase === 'ready' ? (
            <button className="btn sm primary" disabled={s.anyBusy()} title={s.anyBusy() ? 'Waits until the running turn finishes' : undefined} onClick={() => void s.restartToUpdate()}>
              {s.anyBusy() ? 'After this turn' : 'Restart to update'}
            </button>
          ) : (
            <button className="btn sm" disabled={busyCheck} onClick={() => void s.updater.check(true)}>Check for updates</button>
          )}
        </Row>
        <Row title="Engine" desc={s.exe ?? 'not found'} />
        <Row title="Chats are stored in" desc={s.sessionRoot || '~/.ramharness/ram-events'}>
          {s.sessionRoot && <button className="btn sm" onClick={() => void openPath(s.sessionRoot)}>Open</button>}
        </Row>
        <Row title="Open source" desc="Built with Tauri, React, marked, highlight.js, DOMPurify and OpenUI (MIT) for generative UI." />
      </Section>
    </Page>
  );
}
