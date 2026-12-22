// Plugins: what is added, and adding more after a look at what is inside.

import { useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { openPath } from '@tauri-apps/plugin-opener';
import { store } from '../lib/store';
import { Row, Switch, confirmAction } from '../components/common';
import * as Icon from '../components/icons';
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

/** Public collections to start from. */
const PLACES = ['anthropics/claude-plugins-official', 'anthropics/skills'];

/** How many offers show before a filter is needed. */
const SHOWN = 40;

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

export function Plugins() {
  const added = useCli<{ plugins: Added[]; skipped: string[] }>(['plugins']);
  const [busy, setBusy] = useState('');
  const [source, setSource] = useState('');
  const [from, setFrom] = useState('');
  const [offers, setOffers] = useState<Offer[] | null>(null);
  const [filter, setFilter] = useState('');
  const [open, setOpen] = useState('');
  const [error, setError] = useState('');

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
      void store.restartIdleEngines();
    }
  };

  const look = async (place: string) => {
    const where = place.trim();
    if (!where || busy) return;
    setSource(where);
    setBusy('look');
    setError('');
    setOffers(null);
    setFilter('');
    try {
      const found = await store.cliJson<{ plugins: Offer[] }>(['plugins', 'look', where], true);
      setFrom(where);
      setOffers(found.plugins);
      setOpen(found.plugins.length === 1 ? found.plugins[0].name : '');
    } catch (e) {
      setError(plain(e));
    } finally {
      setBusy('');
    }
  };

  const expand = async (offer: Offer) => {
    if (open === offer.name) return setOpen('');
    setOpen(offer.name);
    if (offer.contents) return;
    setBusy(`open ${offer.name}`);
    try {
      const found = await store.cliJson<{ plugins: Offer[] }>(['plugins', 'look', from, '--name', offer.name], true);
      setOffers((all) => all?.map((o) => (o.name === offer.name ? { ...o, ...found.plugins[0] } : o)) ?? null);
    } catch (e) {
      setOpen('');
      store.toast(plain(e), 'error');
    } finally {
      setBusy('');
    }
  };

  const mark = (name: string, installed: boolean) =>
    setOffers((all) => all?.map((o) => (o.name === name ? { ...o, installed } : o)) ?? null);

  const add = async (offer: Offer) => {
    const args = ['plugins', 'add', from, ...(offers!.length > 1 ? ['--name', offer.name] : []), ...(offer.seen ? ['--seen', offer.seen] : [])];
    if (!(await run(`add ${offer.name}`, args))) return;
    mark(offer.name, true);
    setOpen('');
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
  const matching = (offers ?? []).filter((o) => !needle || `${o.name} ${o.description}`.toLowerCase().includes(needle));

  return (
    <Page title="Plugins" lead="Bundles of skills, commands, subagents, hooks and servers in Claude Code's plugin format. They work in the terminal too.">
      <Section title="Added">
        {!added.data ? <Loading error={added.error} /> : added.data.plugins.length === 0 ? (
          <Row title="No plugins yet" desc="Look at a collection below, or add one from a folder." />
        ) : added.data.plugins.map((p) => {
          // Only what this app put in place can be changed here.
          const mine = p.id.endsWith('@local');
          return (
            <div className="list-item" key={p.id}>
              <div className="lbl">
                <b>{p.name} {p.version && <span className="tag">{p.version}</span>} {!p.on && <span className="tag">off</span>}</b>
                <span>{p.description}</span>
                <span>{[p.on ? summary(p) : '', p.source ? `from ${p.source}` : ''].filter(Boolean).join(' · ')}</span>
              </div>
              <button className="icon-btn sm" title="Open folder" aria-label={`Open the folder of ${p.name}`} onClick={() => void openPath(p.root).catch((e) => store.toast(String(e), 'error'))}><Icon.Folder size={14} /></button>
              {mine && (
                <>
                  {p.source && <button className="btn sm" disabled={!!busy} onClick={() => void update(p)}>{busy === p.id ? 'Updating…' : 'Update'}</button>}
                  <button className="btn sm danger" disabled={!!busy} onClick={() => void remove(p)}>Remove</button>
                  <Switch on={p.on} label={`Use ${p.name}`} onChange={(on) => { if (!busy) void run(`switch ${p.id}`, ['plugins', on ? 'on' : 'off', p.name]); }} />
                </>
              )}
            </div>
          );
        })}
        {added.data?.skipped.map((note, i) => (
          <div className="list-item" key={i}><div className="lbl"><span>{note}</span></div></div>
        ))}
      </Section>

      <Section title="Add more" lead="A Git address, owner/repo on GitHub, or a folder. You see what is inside before anything is added.">
        <form className="source" onSubmit={(e) => { e.preventDefault(); void look(source); }}>
          <input className="input" aria-label="Where to look" placeholder="owner/repo" value={source} onChange={(e) => setSource(e.target.value)} />
          <button type="button" className="btn" disabled={!!busy} onClick={async () => { const dir = (await openDialog({ directory: true, title: 'A plugin or skill folder' })) as string | null; if (dir) void look(dir); }}><Icon.Folder size={14} /> Folder</button>
          <button type="submit" className="btn primary" disabled={!!busy || !source.trim()}>Look</button>
        </form>
        {!offers && busy !== 'look' && !error && PLACES.map((place) => (
          <Row key={place} title={place} desc="Published by Anthropic on GitHub."><button className="btn sm" disabled={!!busy} onClick={() => void look(place)}>Look</button></Row>
        ))}
        {busy === 'look' && <Row title={`Looking at ${source}…`} />}
        {error && <Row title="Could not look there" desc={error}><button className="btn sm" onClick={() => setError('')}>Back</button></Row>}
        {offers && (
          <>
            <div className="offers-head">
              <span className="count">{needle ? `${matching.length} of ${offers.length}` : offers.length} in {from}</span>
              {offers.length > 6 && <input className="input sm" aria-label="Filter plugins" placeholder="Filter" value={filter} onChange={(e) => setFilter(e.target.value)} />}
              <button className="btn sm ghost" onClick={() => { setOffers(null); setSource(''); }}>Back</button>
            </div>
            {matching.slice(0, SHOWN).map((offer) => (
              <div className="offer" key={offer.name}>
                <div className="list-item">
                  <div className="lbl">
                    <b>{offer.name} {offer.installed && <span className="tag ok">added</span>}</b>
                    <span>{offer.description}</span>
                  </div>
                  <button className="btn sm" aria-expanded={open === offer.name} disabled={!!busy} onClick={() => void expand(offer)}>{busy === `open ${offer.name}` ? 'Looking…' : open === offer.name ? 'Close' : 'What’s inside'}</button>
                </div>
                {open === offer.name && offer.contents && (
                  <>
                    <Inside contents={offer.contents} />
                    {!offer.installed && (
                      <div className="save-bar">
                        <button className="btn sm primary" disabled={!!busy} onClick={() => void add(offer)}>{busy === `add ${offer.name}` ? 'Adding…' : `Add ${offer.name}`}</button>
                      </div>
                    )}
                  </>
                )}
              </div>
            ))}
            {matching.length > SHOWN && <Row title={`${matching.length - SHOWN} more`} desc="Filter to find them." />}
            {matching.length === 0 && <Row title="Nothing matches" />}
          </>
        )}
      </Section>
    </Page>
  );
}
