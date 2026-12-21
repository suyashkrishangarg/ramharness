// Picks a model, and how it answers. One popup for the message box and Settings: search every
// model your providers offer, star the ones you use, and change any setting the model takes.

import { useEffect, useMemo, useRef, useState } from 'react';
import { type ModelInfo, byInterest, matches, modelName, providerName } from '../lib/models';
import { type Chat, useStore } from '../lib/store';
import { ModelTuning } from './ModelTuning';
import { formatTokens, useDismiss } from './common';
import * as Icon from './icons';

/** Long lists (OpenRouter's) open in parts. */
const PREVIEW = 40;
/** The list is asked for again when the picker opens and it is older than this. */
const STALE = 5 * 60_000;

interface Row {
  key: string;
  route: string;
  info?: ModelInfo;
}
interface Group {
  key: string;
  label: string;
  note?: string;
  rows: Row[];
  more: number;
}

function useGroups(query: string, current: string, expanded: Set<string>): Group[] {
  const s = useStore();
  return useMemo(() => {
    const groups: Group[] = [];
    const q = query.trim();
    const row = (route: string, key: string): Row => ({ key: `${key}/${route}`, route, info: s.modelInfo(route) });
    const starred = s.settings.favoriteModels;
    const mine = (starred.includes(current) || !current ? starred : [current, ...starred]).filter(
      (r) => s.readiness(r) !== 'missing' && (!q || matches(r, s.modelInfo(r), q)),
    );
    if (mine.length) groups.push({ key: 'mine', label: 'Yours', rows: mine.map((r) => row(r, 'mine')), more: 0 });
    for (const p of s.catalog) {
      if (!p.configured) continue;
      const all = p.models
        .filter((m) => !q || matches(`${p.name}:${m.id}`, m, q))
        .sort((a, b) => Number(s.isNewModel(`${p.name}:${b.id}`)) - Number(s.isNewModel(`${p.name}:${a.id}`)) || byInterest(a, b));
      if (!all.length) {
        // A local server that is not running is not worth a line unless asked for.
        if (p.error && p.error !== 'not running' && !q) groups.push({ key: p.name, label: providerName(p.name), note: p.error, rows: [], more: 0 });
        continue;
      }
      const limit = expanded.has(p.name) ? all.length : q ? 30 : PREVIEW;
      groups.push({
        key: p.name,
        label: providerName(p.name),
        rows: all.slice(0, limit).map((m) => row(`${p.name}:${m.id}`, p.name)),
        more: Math.max(0, all.length - limit),
      });
    }
    // A name typed in full works even when no list has it.
    if (/^[a-z]+:\S+$/.test(q) && !groups.some((g) => g.rows.some((r) => r.route === q))) {
      groups.push({ key: 'typed', label: 'As typed', rows: [row(q, 'typed')], more: 0 });
    }
    return groups;
  }, [query, current, expanded, s.catalog, s.settings.favoriteModels, s.keys]);
}

function facts(info: ModelInfo | undefined): string {
  const out: string[] = [];
  if (info?.context_window) out.push(`${formatTokens(info.context_window)} context`);
  if (info?.reasoning) out.push('thinks');
  if (info?.vision) out.push('sees images');
  if (info?.free) out.push('free');
  return out.join(' · ');
}

export function ModelPicker({
  current,
  onPick,
  onClose,
  chat,
  up = true,
}: {
  current: string;
  onPick: (route: string) => void;
  onClose: () => void;
  /** With a chat, its settings can be changed here too. */
  chat?: Chat;
  up?: boolean;
}) {
  const s = useStore();
  const [query, setQuery] = useState('');
  const [sel, setSel] = useState(0);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [tuning, setTuning] = useState(false);
  const ref = useDismiss<HTMLDivElement>(true, onClose);
  const list = useRef<HTMLDivElement>(null);
  const groups = useGroups(query, current, expanded);
  const rows = groups.flatMap((g) => g.rows);
  const locked = s.catalog.filter((p) => !p.configured);

  useEffect(() => void s.loadCatalog(STALE), []);
  useEffect(() => {
    list.current?.querySelector('.model-row.sel')?.scrollIntoView({ block: 'nearest' });
  }, [sel]);

  const pick = (route: string) => {
    if (s.readiness(route) === 'missing') {
      s.toast(`Add a ${providerName(route)} key first.`);
      s.openSettings('keys');
    } else onPick(route);
    onClose();
  };

  const changed = chat ? Object.keys(chat.modelSettings).length : 0;
  if (chat && tuning)
    return (
      <div className={`pop picker ${up ? 'up' : 'down'}`} ref={ref} role="dialog" aria-label="Model settings">
        <div className="picker-search">
          <button autoFocus className="icon-btn sm" title="Back to the models" onClick={() => setTuning(false)}>
            <Icon.Chevron size={14} style={{ transform: 'rotate(180deg)' }} />
          </button>
          <span className="tune-head">{modelName(current)}</span>
        </div>
        <div className="picker-list tune-list">
          <ModelTuning route={current} settings={chat.modelSettings} ignored={chat.transcript.ignored} onChange={(patch) => void s.setModelSettings(chat, patch)} />
        </div>
      </div>
    );

  return (
    <div className={`pop picker ${up ? 'up' : 'down'}`} ref={ref} role="dialog" aria-label="Choose a model">
      <div className="picker-search">
        <Icon.Search size={15} />
        <input
          autoFocus
          placeholder="Search models"
          aria-label="Search models"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setSel(0);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') { e.preventDefault(); setSel(Math.min(sel + 1, rows.length - 1)); }
            if (e.key === 'ArrowUp') { e.preventDefault(); setSel(Math.max(sel - 1, 0)); }
            if (e.key === 'Enter' && rows[sel]) { e.preventDefault(); pick(rows[sel].route); }
          }}
        />
        <button className="icon-btn sm" title={s.catalogAt ? `Refresh. Read ${new Date(s.catalogAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}` : 'Refresh the list'} disabled={s.catalogLoading} onClick={() => void s.loadCatalog()}>
          {s.catalogLoading ? <span className="spin" /> : <Icon.Retry size={14} />}
        </button>
      </div>
      <div className="picker-list" ref={list}>
        {groups.map((g) => (
          <div key={g.key} role="group" aria-label={g.label}>
            <div className="pop-label">{g.label}</div>
            {g.note && <div className="picker-note">{g.note}</div>}
            {g.rows.map((r) => {
              const i = rows.indexOf(r);
              const star = s.settings.favoriteModels.includes(r.route);
              const detail = facts(r.info);
              return (
                <div key={r.key} className={`model-row ${i === sel ? 'sel' : ''} ${r.route === current ? 'on' : ''}`} onMouseEnter={() => setSel(i)}>
                  <button className="pick" title={r.route} onClick={() => pick(r.route)}>
                    <span>{modelName(r.route)}{s.isNewModel(r.route) && <span className="new">New</span>}</span>
                    <span className="d">
                      {g.key === 'mine' || g.key === 'typed' ? providerName(r.route) : r.info?.id}
                      {detail && ` · ${detail}`}
                    </span>
                  </button>
                  {r.route === current && <Icon.Check size={15} className="tick" />}
                  <button
                    className={`star ${star ? 'on' : ''}`}
                    title={star ? 'Remove from yours' : 'Keep in yours'}
                    aria-pressed={star}
                    onClick={() => s.toggleFavorite(r.route)}
                  >
                    <Icon.Star size={14} filled={star} />
                  </button>
                </div>
              );
            })}
            {g.more > 0 && (
              <button className="picker-more" onClick={() => setExpanded(new Set([...expanded, g.key]))}>
                {g.more} more from {g.label}
              </button>
            )}
          </div>
        ))}
        {!rows.length && (
          <div className="picker-note">{s.catalogLoading ? 'Asking your providers…' : query ? 'No model matches. A full name works too, like ollama:qwen3.5:4b.' : 'Add a key to see its models.'}</div>
        )}
        {!query && locked.length > 0 && (
          <button
            className="picker-more"
            onClick={() => {
              s.openSettings('keys');
              onClose();
            }}
          >
            Add a key for {locked.map((p) => providerName(p.name)).join(', ')}
          </button>
        )}
      </div>
      {chat && (
        <div className="picker-foot">
          <ModelTuning brief route={current} settings={chat.modelSettings} ignored={chat.transcript.ignored} onChange={(patch) => void s.setModelSettings(chat, patch)} />
          <button className="picker-more" onClick={() => setTuning(true)}>
            <span>All settings for this model</span>
            {changed > 0 && <span className="d">{changed} changed</span>}
            <Icon.Chevron size={13} />
          </button>
        </div>
      )}
    </div>
  );
}
