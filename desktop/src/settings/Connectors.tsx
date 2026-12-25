// MCP servers: added by name, or by hand.
import { useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import { store } from '../lib/store';
import { Row, confirmAction } from '../components/common';
import * as Icon from '../components/icons';
import { Menu } from '../components/Menu';
import { Loading, Page, Section, useCli } from './parts';

interface McpServer { name: string; transport: string; url?: string; command?: string; args?: string[]; signed_in?: boolean }
interface Connector { name: string; title: string; description: string; category: string; transport: string; auth: string; added: boolean; requires: string | null; docs?: string }

const where = (sv: McpServer) => sv.url ?? [sv.command, ...(sv.args ?? [])].join(' ');

/** The words of a command line. Quotes keep a path with spaces in one piece. */
export function words(line: string): string[] {
  return [...line.matchAll(/(?:"[^"]*"|'[^']*'|[^\s"'])+/g)].map(([word]) => word.replace(/"([^"]*)"|'([^']*)'/g, (_, a, b) => a ?? b));
}

export function Connectors() {
  const servers = useCli<{ servers: McpServer[]; skipped: string[] }>(['mcp']);
  const dir = useCli<Connector[]>(['connectors']);
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState('');
  const [target, setTarget] = useState('');
  const [busy, setBusy] = useState('');
  const run = async (args: string[], ok: string): Promise<boolean> => {
    setBusy(args.join(' '));
    try {
      const out = await store.cli(args);
      if (out.code === 0) store.toast(ok, 'ok');
      else store.toast(out.stderr.trim().replace(/^error:\s*/i, '') || out.stdout.trim() || 'Failed', 'error');
      return out.code === 0;
    } catch (e) {
      store.toast(String(e), 'error');
      return false;
    } finally {
      setBusy('');
      servers.reload();
      dir.reload();
      void store.renewEngines();
    }
  };
  const add = () => {
    const t = target.trim();
    if (!name.trim() || !t) return;
    if (servers.data?.servers.some((sv) => sv.name === name.trim())) return store.toast(`There is already a server called ${name.trim()}`, 'error');
    const args = /^https?:\/\//.test(t) ? ['mcp', 'add', name.trim(), '--url', t] : ['mcp', 'add', name.trim(), '--', ...words(t)];
    void run(args, `Added ${name}`).then((ok) => {
      if (!ok) return;
      setAdding(false);
      setName('');
      setTarget('');
    });
  };
  return (
    <Page title="Connectors" lead="Let the agent work with other apps and services, such as your issue tracker or notes. Connectors are MCP servers; yours are kept in ~/.ramharness/mcp.json and work in the terminal too.">
      <Section title="Your connectors" action={<button className="btn sm" aria-expanded={adding} onClick={() => setAdding(!adding)}><Icon.Plus size={13} /> Add your own</button>}>
        {adding && (
          <form className="source" onSubmit={(e) => { e.preventDefault(); add(); }}>
            <input autoFocus className="input name" aria-label="Name" placeholder="Name" value={name} onChange={(e) => setName(e.target.value)} />
            <input className="input" aria-label="Address or command" placeholder="https://…/mcp, or npx -y @org/server" value={target} onChange={(e) => setTarget(e.target.value)} />
            <button type="submit" className="btn primary" disabled={!!busy || !name.trim() || !target.trim()}>Add</button>
          </form>
        )}
        {!servers.data ? <Loading error={servers.error} /> : servers.data.servers.length === 0 && !adding ? (
          <Row title="No connectors yet" desc="Pick one below, or add your own." />
        ) : (
          servers.data.servers.map((sv) => (
            <div className="list-item" key={sv.name}>
              <Icon.Plug size={18} />
              <div className="lbl">
                <b>{sv.name} <span className="tag">{sv.transport === 'http' ? 'web' : 'program'}</span> {sv.signed_in && <span className="tag ok">signed in</span>}</b>
                <code>{where(sv)}</code>
              </div>
              {sv.transport === 'http' && !sv.signed_in && (
                <button className="btn sm" disabled={!!busy} onClick={() => void run(['mcp', 'login', sv.name], `Signed in to ${sv.name}`)}>{busy === `mcp login ${sv.name}` ? 'Waiting for the browser…' : 'Sign in'}</button>
              )}
              <Menu
                title={`More for ${sv.name}`}
                className="icon-btn sm"
                align="end"
                disabled={!!busy}
                items={() => [
                  { label: sv.url ? 'Copy address' : 'Copy command', icon: Icon.Copy, run: () => void navigator.clipboard.writeText(where(sv)).then(() => store.toast('Copied', 'ok')) },
                  !!sv.signed_in && { label: 'Sign out', icon: Icon.Key, run: () => void run(['mcp', 'logout', sv.name], `Signed out of ${sv.name}`) },
                  'line',
                  { label: 'Remove…', icon: Icon.Trash, danger: true, run: () => void confirmAction(`Remove ${sv.name}?`, 'Remove', true).then((ok) => { if (ok) void run(['mcp', 'remove', sv.name], `Removed ${sv.name}`); }) },
                ]}
              >
                <Icon.Dots size={16} />
              </Menu>
            </div>
          ))
        )}
        {servers.data?.skipped.map((sk, i) => (
          <div className="list-item" key={i}><div className="lbl"><span>Skipped: {sk}</span></div></div>
        ))}
      </Section>
      <Section title="Directory">
        {!dir.data ? <Loading error={dir.error} /> : dir.data.filter((c) => !c.added).map((c) => (
          <div className="list-item" key={c.name}>
            <div className="lbl">
              <b>{c.title} <span className="tag">{c.category}</span></b>
              <span>{c.description}{c.requires ? ` Needs ${c.requires}.` : ''}</span>
            </div>
            {c.docs && <button className="icon-btn sm" title="Docs" onClick={() => void openUrl(c.docs!)}><Icon.External size={14} /></button>}
              <button className="btn sm" disabled={!!busy} onClick={async () => {
                const args = ['connectors', 'add', c.name];
                if (c.name === 'filesystem' || c.name === 'git') {
                  const p = (await openDialog({ directory: true, title: `Folder for ${c.title}` })) as string | null;
                  if (!p) return;
                  args.push('--path', p);
                }
                void run(args, `Added ${c.title}`);
              }}>Add</button>
          </div>
        ))}
      </Section>
    </Page>
  );
}
