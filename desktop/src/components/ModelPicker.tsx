// Picks a model, and how it answers. A short menu holds the models people use and the effort;
// every other model is in the browser that "All models" opens.

import { type KeyboardEvent, type ReactNode, useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { EFFORTS, MANAGE_USAGE, modelName, providerName, providerOf } from '../lib/models';
import { type Chat, useStore } from '../lib/store';
import { ModelBrowser } from './ModelBrowser';
import { ModelTuning } from './ModelTuning';
import { useDismiss } from './common';
import * as Icon from './icons';

/** The menu shows the current model, the starred ones and the last used, up to this many. */
const SHORT = 7;

/** Up and Down move through a menu's rows. */
function walk(e: KeyboardEvent<HTMLElement>) {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
  e.preventDefault();
  const rows = [...e.currentTarget.querySelectorAll<HTMLElement>('button:not(:disabled)')];
  const at = rows.indexOf(document.activeElement as HTMLElement);
  rows[(at + (e.key === 'ArrowDown' ? 1 : -1) + rows.length) % rows.length]?.focus();
}

function Item({ name, side, on, more, focus, title, onClick }: { name: ReactNode; side?: ReactNode; on?: boolean; more?: boolean; focus?: boolean; title?: string; onClick: () => void }) {
  return (
    <button className="pick-item" autoFocus={focus} aria-current={on || undefined} title={title} onClick={onClick}>
      <span className="n">{name}</span>
      {side && <span className="d">{side}</span>}
      {on && <Icon.Check size={15} className="tick" />}
      {more && <Icon.Chevron size={13} className="tick more" />}
    </button>
  );
}

export function ModelPicker({ current, onPick, onClose, chat, up = true }: {
  current: string;
  onPick: (route: string) => void;
  onClose: () => void;
  /** With a chat, its effort and settings can be changed here too. */
  chat?: Chat;
  up?: boolean;
}) {
  const s = useStore();
  const mine = [...new Set([...s.settings.favoriteModels, ...s.settings.recentModels])].filter((r) => r !== current && s.readiness(r) !== 'missing');
  const [view, setView] = useState<'menu' | 'effort' | 'settings' | 'all'>(current || mine.length ? 'menu' : 'all');
  const ref = useDismiss<HTMLDivElement>(true, onClose);

  const pick = (route: string) => {
    onPick(route);
    s.usedModel(route);
    onClose();
  };
  if (view === 'all') return <ModelBrowser current={current} onPick={pick} onClose={onClose} />;

  const box = (label: string, inside: ReactNode) => (
    <div className={`pop picker ${up ? 'up' : 'down'}`} ref={ref} role="dialog" aria-label={label} onKeyDown={view === 'settings' ? undefined : walk}>{inside}</div>
  );
  const back = (title: string) => (
    <button autoFocus className="pick-back" onClick={() => setView('menu')}>
      <Icon.Chevron size={13} style={{ transform: 'rotate(180deg)' }} />
      <span>{title}</span>
    </button>
  );
  const effort = s.settingsFor(current).find((x) => x.name === 'effort');
  const now = String(chat?.modelSettings.effort ?? '');

  if (chat && view === 'effort' && effort)
    return box('Effort', (
      <>
        {back('Effort')}
        {['', ...(effort.choices ?? [])].map((level) => (
          <button key={level} className="pick-item tall" aria-current={now === level || undefined} onClick={() => { void s.setModelSettings(chat, { effort: level || null }); setView('menu'); }}>
            <span className="n">{EFFORTS[level]?.label ?? level}<span className="d">{EFFORTS[level]?.desc}</span></span>
            {now === level && <Icon.Check size={15} className="tick" />}
          </button>
        ))}
      </>
    ));
  if (chat && view === 'settings')
    return box('Model settings', (
      <>
        {back(`${modelName(current)} settings`)}
        <div className="tune-list">
          <ModelTuning route={current} settings={chat.modelSettings} ignored={chat.transcript.ignored} onChange={(patch) => void s.setModelSettings(chat, patch)} />
        </div>
      </>
    ));

  const changed = chat ? Object.keys(chat.modelSettings).filter((k) => k !== 'effort').length : 0;
  const thinks = s.modelInfo(current)?.reasoning !== false;
  return box('Choose a model', (
    <>
      {(current ? [current, ...mine] : mine).slice(0, SHORT).map((r, i) => (
        <Item key={r} focus={i === 0} name={modelName(r)} side={providerName(r)} on={r === current} title={r} onClick={() => pick(r)} />
      ))}
      <Item name="All models" more onClick={() => setView('all')} />
      {chat && current && (
        <>
          <hr />
          {effort && thinks && <Item name="Effort" side={EFFORTS[now]?.label ?? now} more onClick={() => setView('effort')} />}
          <Item name="Model settings" side={changed ? `${changed} changed` : undefined} more onClick={() => setView('settings')} />
        </>
      )}
      {providerOf(current) === 'chatgpt' && (
        <>
          <hr />
          <Item name={<><Icon.ChatGpt size={14} /> Using ChatGPT plan</>} side="Manage usage" onClick={() => void openUrl(MANAGE_USAGE)} />
        </>
      )}
    </>
  ));
}
