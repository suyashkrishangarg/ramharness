// Every model of every provider, in a window with room to read: providers on the left, search on
// top, one row per model.

import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react';
import { type ModelInfo, type ProviderInfo, byInterest, makerOf, matches, modelName, otherJob, providerName } from '../lib/models';
import { useStore } from '../lib/store';
import { formatTokens } from './common';
import * as Icon from './icons';

/** The list is asked for again when the window opens and it is older than this. */
const STALE = 5 * 60_000;

interface Row { route: string; info?: ModelInfo }
interface Group { label: string; note?: string; rows: Row[] }

function facts(info: ModelInfo | undefined): string[] {
  return [
    ...(info?.context_window ? [`${formatTokens(info.context_window)} context`] : []),
    ...(info?.vision ? ['Images'] : []),
    ...(info?.reasoning ? ['Thinks'] : []),
    ...(info?.free ? ['Free'] : []),
  ];
}

/** `rows` under the names of the companies that made them, in the order they first show. Those with
 * a single model share one heading. */
function byMaker(rows: Row[], provider: string): Group[] {
  const groups = new Map<string, Row[]>();
  for (const row of rows) {
    const maker = makerOf(row.route) ?? provider;
    groups.set(maker, [...(groups.get(maker) ?? []), row]);
  }
  const several = [...groups].filter(([, list]) => list.length > 1).map(([label, list]) => ({ label, rows: list }));
  const single = [...groups.values()].filter((list) => list.length === 1).flat();
  if (!single.length) return several;
  return [...several, { label: several.length ? 'Other makers' : provider, rows: single }];
}

export function ModelBrowser({ current, onPick, onClose }: { current: string; onPick: (route: string) => void; onClose: () => void }) {
  const s = useStore();
  const box = useRef<HTMLDialogElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [tab, setTab] = useState('all');
  const [query, setQuery] = useState('');
  const [sel, setSel] = useState(-1);
  const [others, setOthers] = useState(false);

  useEffect(() => {
    box.current?.showModal();
    void s.loadCatalog(STALE);
  }, []);
  useEffect(() => {
    list.current?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }, [sel]);
  useEffect(() => {
    list.current?.scrollTo(0, 0);
    setSel(query ? 0 : -1);
  }, [tab, query]);

  const ready = s.catalog.filter((p) => p.configured && (p.models.length > 0 || p.title || (p.error && p.error !== 'not running')));
  const locked = s.catalog.filter((p) => !p.configured);
  const starred = s.settings.favoriteModels;

  const { groups, hidden } = useMemo(() => {
    const q = query.trim();
    let left = 0;
    const rowsOf = (p: ProviderInfo): Row[] => {
      const all = p.models
        .filter((m) => !q || matches(`${p.name}:${m.id}`, m, q))
        // A ChatGPT plan's list comes in OpenAI's own order.
        .sort((a, b) => p.name === 'chatgpt' ? 0 : Number(s.isNewModel(`${p.name}:${b.id}`)) - Number(s.isNewModel(`${p.name}:${a.id}`)) || byInterest(a, b));
      // Drawing, speech and other jobs stay out of the way until they are asked for.
      const chat = q || others ? all : all.filter((m) => !otherJob(m.id));
      left += all.length - chat.length;
      return chat.map((info) => ({ route: `${p.name}:${info.id}`, info }));
    };
    const out: Group[] = [];
    if (tab === 'yours') {
      out.push({ label: 'Starred', rows: starred.map((route) => ({ route, info: s.modelInfo(route) })).filter((r) => !q || matches(r.route, r.info, q)) });
    } else if (tab === 'new') {
      for (const p of ready) out.push({ label: providerName(p.name), rows: rowsOf(p).filter((r) => s.isNewModel(r.route)) });
    } else if (tab === 'all') {
      for (const p of ready) out.push({ label: providerName(p.name), note: p.models.length ? undefined : p.error, rows: rowsOf(p) });
    } else {
      const p = ready.find((x) => x.name === tab);
      if (p) {
        if (p.error) out.push({ label: providerName(p.name), note: p.error, rows: [] });
        out.push(...byMaker(rowsOf(p), providerName(p.name)));
      }
    }
    // A name typed in full works even when no list has it.
    if (/^[a-z][a-z0-9-]*:\S+$/.test(q) && !out.some((g) => g.rows.some((r) => r.route === q))) out.push({ label: 'As typed', rows: [{ route: q }] });
    return { groups: out.filter((g) => g.rows.length || g.note), hidden: tab === 'yours' || tab === 'new' ? 0 : left };
  }, [tab, query, others, s.catalog, starred]);
  const rows = groups.flatMap((g) => g.rows);
  const fresh = ready.reduce((n, p) => n + p.models.filter((m) => s.isNewModel(`${p.name}:${m.id}`) && !otherJob(m.id)).length, 0);

  const toProviders = () => {
    onClose();
    s.openSettings('keys');
  };
  const nav = (id: string, label: string, side?: ReactNode) => (
    <button key={id} className={tab === id ? 'on' : ''} aria-current={tab === id || undefined} onClick={() => setTab(id)}>
      <span>{label}</span>
      {side !== undefined && <span className="d">{side}</span>}
    </button>
  );

  return (
    <dialog
      ref={box}
      className="modal browser"
      aria-label="All models"
      onCancel={(e) => { e.preventDefault(); onClose(); }}
      onMouseDown={(e) => { e.stopPropagation(); if (e.target === box.current) onClose(); }}
    >
      <div className="browser-in">
        <header>
          <Icon.Search size={16} />
          <input
            autoFocus
            placeholder="Search models"
            aria-label="Search models"
            value={query}
            onChange={(e) => { setQuery(e.target.value); if (tab === 'yours' || tab === 'new') setTab('all'); }}
            onKeyDown={(e) => {
              if (e.key === 'ArrowDown') { e.preventDefault(); setSel(Math.min(sel + 1, rows.length - 1)); }
              if (e.key === 'ArrowUp') { e.preventDefault(); setSel(Math.max(sel - 1, 0)); }
              if (e.key === 'Enter' && rows[sel]) { e.preventDefault(); onPick(rows[sel].route); }
            }}
          />
          <span className="d">{s.catalogLoading ? 'Updating…' : s.catalogAt ? `Updated ${new Date(s.catalogAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}` : ''}</span>
          <button className="icon-btn sm" title="Update the list" disabled={s.catalogLoading} onClick={() => void s.loadCatalog()}>
            {s.catalogLoading ? <span className="spin" /> : <Icon.Retry size={14} />}
          </button>
          <button className="icon-btn sm" title="Close" onClick={onClose}><Icon.X size={15} /></button>
        </header>
        <nav aria-label="Providers">
          {nav('all', 'All')}
          {starred.length > 0 && nav('yours', 'Starred', starred.length)}
          {fresh > 0 && nav('new', 'New', fresh)}
          <div className="nav-label">Providers</div>
          {ready.map((p) => nav(p.name, providerName(p.name), p.models.length || '!'))}
          {locked.map((p) => (
            <button key={p.name} className="locked" onClick={toProviders}><span>{providerName(p.name)}</span><span className="d">{p.name === 'chatgpt' ? 'Sign in' : 'Add key'}</span></button>
          ))}
          <button className="add" onClick={toProviders}><Icon.Plus size={14} /><span>Add a provider</span></button>
        </nav>
        <div className="browser-list" ref={list}>
          {groups.map((g) => (
            <section key={g.label} aria-label={g.label}>
              <h5>{g.label}</h5>
              {g.note && <p className="picker-note">It {g.note}. Check its key and address under Settings, Providers.</p>}
              {g.rows.map((r) => {
                const i = rows.indexOf(r);
                const star = starred.includes(r.route);
                return (
                  <div key={r.route} className={`model-row ${i === sel ? 'sel' : ''} ${r.route === current ? 'on' : ''}`}>
                    <button className="pick" aria-current={r.route === current || undefined} onClick={() => onPick(r.route)}>
                      <span className="n">
                        {modelName(r.route)}
                        {s.isNewModel(r.route) && <span className="new">New</span>}
                        {r.route === current && <Icon.Check size={15} className="tick" />}
                      </span>
                      <span className="d id">{tab === 'yours' ? r.route : (r.info?.id ?? r.route)}</span>
                      <span className="d facts">{facts(r.info).join(' · ')}</span>
                    </button>
                    <button className={`star ${star ? 'on' : ''}`} title={star ? 'Take out of the short menu' : 'Keep in the short menu'} aria-pressed={star} onClick={() => s.toggleFavorite(r.route)}>
                      <Icon.Star size={15} filled={star} />
                    </button>
                  </div>
                );
              })}
            </section>
          ))}
          {!rows.length && !groups.length && (
            <p className="picker-note">{s.catalogLoading ? 'Asking your providers…' : query ? 'No model matches. A full name works too, like ollama:qwen3.5:4b.' : 'Add a provider to see its models.'}</p>
          )}
          {!query && (hidden > 0 || others) && (
            <button className="picker-more" onClick={() => setOthers(!others)}>{others ? 'Hide models for drawing, speech and other jobs' : `Show ${hidden} more for drawing, speech and other jobs`}</button>
          )}
        </div>
      </div>
    </dialog>
  );
}
