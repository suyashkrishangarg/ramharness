// Plugins: what is added, and a catalogue to add from. A look inside comes before every add.

import { useEffect, useRef, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { openPath } from '@tauri-apps/plugin-opener';
import { store } from '../lib/store';
import { Row, Switch, confirmAction } from '../components/common';
import * as Icon from '../components/icons';
import { Menu } from '../components/Menu';
import { Loading, Page, Section, useCli } from './parts';

interface Added {
  id: string;
  name: string;
  on: boolean;
  source: string | null;
  version: string | null;
  description: string;
  root: string;
  skills: string[];
  commands: string[];
  agents: string[];
  hooks: number;
  mcp_servers: string[];
}

export interface Contents {
  skills: string[];
  commands: string[];
  agents: string[];
  hooks: string[];
  mcp_servers: string[];
  programs: boolean;
  monitors: number;
}

interface Offer {
  name: string;
  description: string;
  installed: boolean;
  contents: Contents | null;
  seen: string | null;
}

/** Public collections to start from, both published by Anthropic on GitHub. */
const PLACES = [
  { from: 'anthropics/claude-plugins-official', label: 'Plugins' },
  { from: 'anthropics/skills', label: 'Skills' },
];

/** A place by the end of its path: the whole path is in the box above. */
const short = (place: string) => (/^([a-z]:|\/|~)/i.test(place) ? place.split(/[\\/]/).filter(Boolean).pop()! : place);

/** How many offers show before "Show all". */
const SHOWN = 12;

/** What each place offered, without what is inside: a list to show at once while it asks again. */
const LISTS = 'ramharness.plugin-lists.v1';
function savedLists(): Record<string, Offer[]> {
  try {
    return JSON.parse(localStorage.getItem(LISTS) ?? '{}');
  } catch {
    return {};
  }
}
const looked = new Map(Object.entries(savedLists()));
/** Places asked since the app started. */
const fresh = new Set<string>();

/** An engine error without its "error:" label. */
const plain = (e: unknown) => String((e as Error)?.message ?? e).replace(/^error:\s*/i, '');

const count = (n: number, one: string) => (n > 0 ? [`${n} ${one}${n === 1 ? '' : 's'}`] : []);

/** What a plugin adds, as "2 skills, 1 command". */
export function summary(p: Pick<Added, 'skills' | 'commands' | 'agents' | 'hooks' | 'mcp_servers'>): string {
  return [
    ...count(p.skills.length, 'skill'),
    ...count(p.commands.length, 'command'),
    ...count(p.agents.length, 'subagent'),
    ...count(p.hooks, 'hook'),
    ...count(p.mcp_servers.length, 'server'),
  ].join(', ');
}

/** True when a plugin starts programs without being asked each time. */
export function runsPrograms(c: Contents): boolean {
  return c.hooks.length > 0 || c.mcp_servers.length > 0 || c.programs || c.monitors > 0;
}

function Inside({ contents: c }: { contents: Contents }) {
  const names = ([['Skills', c.skills], ['Commands', c.commands], ['Subagents', c.agents]] as const).filter(([, list]) => list.length > 0);
  return (
    <div className="inside">
      {names.length > 0 && (
        <dl>
          {names.map(([what, list]) => (
            <div key={what}><dt>{what}</dt><dd>{list.join(', ')}</dd></div>
          ))}
        </dl>
      )}
      {runsPrograms(c) ? (
        <>
          <p><b>Runs programs on this computer</b> with your rights, outside the command sandbox. Add it only if you trust who made it.</p>
          {(c.hooks.length > 0 || c.mcp_servers.length > 0) && (
            <pre className="pre-out">{[...c.hooks, ...c.mcp_servers.map((s) => `Server ${s}`)].join('\n')}</pre>
          )}
          {c.monitors > 0 && <p>It also keeps {c.monitors} background {c.monitors === 1 ? 'monitor' : 'monitors'} running.</p>}
          {c.programs && <p>It also brings its own commands for the agent’s shell.</p>}
        </>
      ) : (
        <p>It runs nothing by itself. The agent reads its instructions, and commands it suggests follow your permission rules.</p>
      )}
    </div>
  );
}

/** What a plugin brings, over the page, with the button that adds it. */
function OfferWindow({ offer, from, busy, onAdd, onClose }: { offer: Offer; from: string; busy: boolean; onAdd: () => void; onClose: () => void }) {
  const box = useRef<HTMLDialogElement>(null);
  useEffect(() => box.current?.showModal(), []);
  return (
    <dialog ref={box} className="modal tune-window" aria-label={offer.name} onCancel={(e) => { e.preventDefault(); onClose(); }} onMouseDown={(e) => { e.stopPropagation(); if (e.target === box.current) onClose(); }}>
      <header>
        <div>
          <h4>{offer.name}</h4>
          <span className="d">From {short(from)}</span>
        </div>
        <button className="icon-btn" title="Close (Esc)" onClick={onClose}><Icon.X size={17} /></button>
      </header>
      <div className="tune-in">
        <p>{offer.description}</p>
        {offer.contents ? <Inside contents={offer.contents} /> : <p className="d loading"><span className="spin" /> Looking inside…</p>}
        <div className="save-bar">
          {offer.installed
            ? <span className="tag ok">added</span>
            : <button className="btn primary" disabled={busy || !offer.contents} onClick={onAdd}>{busy && offer.contents ? 'Adding…' : 'Add'}</button>}
        </div>
      </div>
    </dialog>
  );
}

export function Plugins() {
  const added = useCli<{ plugins: Added[]; skipped: string[] }>(['plugins']);
  const [busy, setBusy] = useState('');
  const [source, setSource] = useState('');
  const [own, setOwn] = useState(false);
  const [from, setFrom] = useState(PLACES[0].from);
  const [offers, setOffers] = useState<Offer[] | null>(looked.get(from) ?? null);
  const [filter, setFilter] = useState('');
  const [all, setAll] = useState(false);
  const [open, setOpen] = useState('');
  const [error, setError] = useState('');
  const asked = useRef('');

  /** Runs a command that changes something, and reloads the list. */
  const run = async (key: string, args: string[]): Promise<boolean> => {
    setBusy(key);
    try {
      const out = await store.cli(args);
      const said = (out.code === 0 ? out.stdout : plain(out.stderr)).trim();
      store.toast(said.replace(/^(added|updated|removed) /, (word) => word[0].toUpperCase() + word.slice(1)) || 'Failed', out.code === 0 ? 'ok' : 'error');
      return out.code === 0;
    } catch (e) {
      store.toast(plain(e), 'error');
      return false;
    } finally {
      setBusy('');
      added.reload();
      void store.renewEngines();
    }
  };

  const keep = (place: string, change: (list: Offer[]) => Offer[]) => {
    looked.set(place, change(looked.get(place) ?? []));
    const lists = PLACES.map((x) => [x.from, looked.get(x.from)?.map((o) => ({ ...o, contents: null, seen: null }))]);
    localStorage.setItem(LISTS, JSON.stringify(Object.fromEntries(lists)));
    if (asked.current === place) setOffers(looked.get(place)!);
  };

  const look = async (place: string, again = false) => {
    const where = place.trim();
    if (!where) return;
    asked.current = where;
    setFrom(where);
    setError('');
    setAll(false);
    const known = again ? undefined : looked.get(where);
    setOffers(known ?? null);
    if (known && fresh.has(where)) return;
    try {
      const found = await store.cliJson<{ plugins: Offer[] }>(['plugins', 'look', where], true);
      fresh.add(where);
      keep(where, () => found.plugins);
      if (again && found.plugins.length === 1 && asked.current === where) setOpen(found.plugins[0].name);
    } catch (e) {
      if (asked.current === where && !known) setError(plain(e));
    }
  };
  useEffect(() => {
    void look(from);
    return () => { asked.current = ''; };
  }, []);

  const inside = async (offer: Offer) => {
    setOpen(offer.name);
    if (offer.contents) return;
    try {
      const found = await store.cliJson<{ plugins: Offer[] }>(['plugins', 'look', from, '--name', offer.name], true);
      keep(from, (list) => list.map((o) => (o.name === offer.name ? { ...o, ...found.plugins[0] } : o)));
    } catch (e) {
      setOpen('');
      store.toast(plain(e), 'error');
    }
  };

  const mark = (name: string, installed: boolean) =>
    keep(from, (list) => list.map((o) => (o.name === name ? { ...o, installed } : o)));

  const add = async (offer: Offer) => {
    const args = ['plugins', 'add', from, ...(offers!.length > 1 ? ['--name', offer.name] : []), ...(offer.seen ? ['--seen', offer.seen] : [])];
    if (!(await run(`add ${offer.name}`, args))) return;
    mark(offer.name, true);
    setOpen('');
    setOwn(false);
  };

  const remove = async (p: Added) => {
    if (!(await confirmAction(`Remove ${p.name}? Its files are deleted.`, 'Remove', true))) return;
    if (await run(`remove ${p.id}`, ['plugins', 'remove', p.name])) mark(p.name, false);
  };

  const update = async (p: Added) => {
    const runs = p.hooks > 0 || p.mcp_servers.length > 0;
    if (runs && !(await confirmAction(`Update ${p.name}? It runs programs on this computer, and the new version may run different ones.`, 'Update'))) return;
    void run(p.id, ['plugins', 'update', p.name]);
  };

  const needle = filter.trim().toLowerCase();
  const has = (o: { name: string; description: string }) => !needle || `${o.name} ${o.description}`.toLowerCase().includes(needle);
  const matching = (offers ?? []).filter(has);
  const shown = all || needle ? matching.slice(0, 200) : matching.slice(0, SHOWN);
  const chosen = offers?.find((o) => o.name === open);
  const mineList = (added.data?.plugins ?? []).filter(has);

  return (
    <Page title="Plugins" lead="Teach the agent new things. A plugin can bring skills, commands, subagents, hooks and connectors; Claude Code's plugins work here, and in the terminal too.">
      <div className="page-tools">
        <input className="input" aria-label="Search plugins" placeholder="Search plugins" value={filter} onChange={(e) => setFilter(e.target.value)} />
        <button className="btn" aria-expanded={own} onClick={() => setOwn(!own)}><Icon.Plus size={14} /> Add your own</button>
      </div>
      {own && (
        <form className="source" onSubmit={(e) => { e.preventDefault(); void look(source, true); }}>
          <input autoFocus className="input" aria-label="Where to look" placeholder="owner/repo on GitHub, or a Git address" value={source} onChange={(e) => setSource(e.target.value)} />
          <button type="button" className="btn" onClick={async () => { const dir = (await openDialog({ directory: true, title: 'A plugin or skill folder' })) as string | null; if (dir) { setSource(dir); void look(dir, true); } }}><Icon.Folder size={14} /> Folder</button>
          <button type="submit" className="btn primary" disabled={!source.trim()}>Look inside</button>
        </form>
      )}
      <Section title="Your plugins">
        {!added.data ? <Loading error={added.error} /> : !mineList.length ? (
          <Row title={needle ? 'None of yours match' : 'No plugins yet'} desc={needle ? undefined : 'Pick one below. You see what is inside before it is added.'} />
        ) : mineList.map((p) => {
          // Only what this app put in place can be changed here.
          const mine = p.id.endsWith('@local');
          return (
            <div className="list-item" key={p.id}>
              <Icon.Plug size={18} />
              <div className="lbl">
                <b>{p.name} {!p.on && <span className="tag">off</span>}</b>
                <span>{p.description}</span>
                <span>{[p.on ? summary(p) : '', p.version ? `version ${p.version}` : ''].filter(Boolean).join(' · ')}</span>
              </div>
              {mine && <Switch on={p.on} label={`Use ${p.name}`} onChange={(on) => { if (!busy) void run(`switch ${p.id}`, ['plugins', on ? 'on' : 'off', p.name]); }} />}
              <Menu
                title={`More for ${p.name}`}
                className="icon-btn sm"
                align="end"
                disabled={!!busy}
                items={() => [
                  { label: 'Open its folder', icon: Icon.Folder, run: () => void openPath(p.root).catch((e) => store.toast(String(e), 'error')) },
                  mine && !!p.source && { label: 'Update', icon: Icon.Retry, run: () => void update(p) },
                  mine && 'line',
                  mine && { label: 'Remove…', icon: Icon.Trash, danger: true, run: () => void remove(p) },
                ]}
              >
                <Icon.Dots size={16} />
              </Menu>
            </div>
          );
        })}
        {!needle && added.data?.skipped.map((note, i) => (
          <div className="list-item" key={i}><div className="lbl"><span>{note}</span></div></div>
        ))}
      </Section>

      <Section
        title={PLACES.some((x) => x.from === from) ? 'From Anthropic' : `From ${short(from)}`}
        action={
          <div className="seg small">
            {PLACES.map((x) => <button key={x.from} className={from === x.from ? 'on' : ''} aria-pressed={from === x.from} onClick={() => void look(x.from)}>{x.label}</button>)}
          </div>
        }
      >
        {error ? (
          <Row title="Could not look there" desc={error}><button className="btn sm" onClick={() => void look(from, true)}>Try again</button></Row>
        ) : !offers ? (
          <p className="d loading"><span className="spin" /> Reading the list…</p>
        ) : !matching.length ? (
          <Row title="Nothing matches" />
        ) : (
          <>
            <div className="offers">
              {shown.map((offer) => (
                <button key={offer.name} className="offer" title={offer.description} onClick={() => void inside(offer)}>
                  <span className="tile" aria-hidden="true">{offer.name[0]?.toUpperCase()}</span>
                  <span className="main"><b>{offer.name}</b><span className="d">{offer.description}</span></span>
                  {offer.installed ? <Icon.Check size={16} className="tick" aria-label="Added" /> : <Icon.Plus size={16} />}
                </button>
              ))}
            </div>
            {shown.length < matching.length && <button className="btn sm more-rows" onClick={() => setAll(true)}>{needle || all ? `${matching.length - shown.length} more. Search to find them.` : `Show all ${matching.length}`}</button>}
          </>
        )}
      </Section>
      {chosen && <OfferWindow offer={chosen} from={from} busy={busy === `add ${chosen.name}`} onAdd={() => void add(chosen)} onClose={() => setOpen('')} />}
    </Page>
  );
}
