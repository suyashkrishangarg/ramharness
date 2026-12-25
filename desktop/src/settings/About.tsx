// Version, updates and where chats are kept; and the list of keys.
import { useEffect, useState } from 'react';
import { openPath } from '@tauri-apps/plugin-opener';
import { getVersion } from '@tauri-apps/api/app';
import { keys } from '../lib/platform';
import { IDS, SHORTCUTS, type ShortcutId, keysOf, pressed, refusal } from '../lib/shortcuts';
import { useStore } from '../lib/store';
import type { UpdateState } from '../lib/updater';
import { Row } from '../components/common';
import * as Icon from '../components/icons';
import { Page, Section } from './parts';

/** Keys that stay as they are. */
const FIXED: [string, string][] = [
  ['Ctrl+Plus / Ctrl+Minus / Ctrl+0', 'Larger, smaller, or usual size'],
  ['Alt+Left / Alt+Right', 'Back and forward'],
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

/** A button that shows keys, and takes the next ones pressed once it is clicked. */
function KeyButton({ name, value, onChange, check }: { name: string; value: string; onChange: (combo: string) => void; check: (combo: string) => string }) {
  const s = useStore();
  const [on, setOn] = useState(false);
  const take = (e: React.KeyboardEvent) => {
    if (!on || e.key === 'Tab') return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape') return setOn(false);
    const combo = e.key === 'Backspace' || e.key === 'Delete' ? '' : pressed(e.nativeEvent);
    if (combo === null) return;
    const why = combo && check(combo);
    if (why) return s.toast(why, 'error');
    onChange(combo);
    setOn(false);
  };
  return (
    <button className={`btn sm key-btn ${on ? 'on' : ''}`} aria-label={`${name}: ${value ? keys(value) : 'no keys'}. Change`} onClick={() => setOn(!on)} onKeyDown={take} onBlur={() => setOn(false)}>
      {on ? 'Press the keys…' : value ? keys(value) : 'None'}
    </button>
  );
}

export function Shortcuts() {
  const s = useStore();
  const { shortcuts } = s.settings;
  const set = (id: ShortcutId, combo: string) => s.update({ shortcuts: { ...shortcuts, [id]: combo } });
  const reset = (id: ShortcutId) => {
    const { [id]: _, ...rest } = shortcuts;
    s.update({ shortcuts: rest });
  };
  return (
    <Page title="Keyboard" lead="Click keys to change them. Backspace leaves an action without keys, Esc cancels.">
      <Section title="Yours to change">
        {IDS.map((id) => (
          <Row key={id} title={SHORTCUTS[id].label}>
            {shortcuts[id] !== undefined && (
              <button className="icon-btn sm" title={`Back to ${keys(SHORTCUTS[id].keys)}`} onClick={() => reset(id)}><Icon.Undo size={14} /></button>
            )}
            <KeyButton name={SHORTCUTS[id].label} value={keysOf(id, shortcuts)} onChange={(c) => set(id, c)} check={(c) => refusal(id, c, shortcuts)} />
          </Row>
        ))}
        <Row title="Quick question, from any app" desc="A small box over whatever you are doing. What you ask starts a chat.">
          <KeyButton name="Quick question" value={s.settings.quickKeys} onChange={(c) => s.update({ quickKeys: c })} check={(c) => (c.split('+').length < 3 ? 'Use three keys, so they do not get in the way of other apps.' : '')} />
        </Row>
      </Section>
      <Section title="Always the same">
        {FIXED.map(([k, d]) => (
          <Row key={k} title={d}><span className="kbd">{keys(k)}</span></Row>
        ))}
      </Section>
    </Page>
  );
}

function updateText(state: UpdateState): string {
  switch (state.phase) {
    case 'idle': return 'Checks quietly when the app starts.';
    case 'checking': return 'Checking…';
    case 'current': return 'You have the latest version.';
    case 'downloading': {
      const part = state.total ? ` (${Math.round((state.got / state.total) * 100)}%)` : '';
      return `Downloading version ${state.version}${part}…`;
    }
    case 'ready':
      return state.failed
        ? `Version ${state.version} could not be installed: ${state.failed}`
        : `Version ${state.version} is downloaded. Restart to install it.`;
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
          {u.phase === 'ready' ? (
            <button className="btn sm primary" disabled={s.anyBusy()} title={s.anyBusy() ? 'Waits until the running turn finishes' : undefined} onClick={() => void s.restartToUpdate()}>
              {s.anyBusy() ? 'After this turn' : u.failed ? 'Try again' : 'Restart to update'}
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
