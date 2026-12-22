// MCP servers: added by name, or by hand.
import { useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import { store } from '../lib/store';
import { Row, confirmAction } from '../components/common';
import * as Icon from '../components/icons';
import { Loading, Page, Section, useCli } from './parts';

interface McpServer { name: string; transport: string; url?: string; command?: string; args?: string[]; signed_in?: boolean }
interface Connector { name: string; title: string; description: string; category: string; transport: string; auth: string; added: boolean; requires: string | null; docs?: string }

export function Connectors() {
  const servers = useCli<{ servers: McpServer[]; skipped: string[] }>(['mcp']);
  const dir = useCli<Connector[]>(['connectors']);
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState('');
  const [target, setTarget] = useState('');
  const [busy, setBusy] = useState('');
  const run = async (args: string[], ok: string) => {
    setBusy(args.join(' '));
    try {
      const out = await store.cli(args);
      if (out.code === 0) store.toast(ok, 'ok');
      else store.toast(out.stderr.trim() || out.stdout.trim() || 'Failed', 'error');
    } finally {
      setBusy('');
      servers.reload();
      dir.reload();
      void store.restartIdleEngines();
    }
  };
  const add = () => {
    const t = target.trim();
    if (!name.trim() || !t) return;
    const args = /^https?:\/\//.test(t) ? ['mcp', 'add', name.trim(), '--url', t] : ['mcp', 'add', name.trim(), '--', ...t.split(/\s+/)];
    void run(args, `Added ${name}`).then(() => {
      setAdding(false);
      setName('');
      setTarget('');
    });
  };
  return (
    <Page title="Connectors" lead="MCP servers give the agent tools from other apps and services. Servers you add here go in ~/.ramharness/mcp.json and work in the terminal too.">
      <Section title="Your servers" action={<button className="btn sm" onClick={() => setAdding(!adding)}><Icon.Plus size={13} /> Add server</button>}>
        {adding && (
          <Row stack title="New server" desc="A command to start (stdio), or an https address (Streamable HTTP).">
            <div className="grid-2">
              <input className="input" placeholder="name" value={name} onChange={(e) => setName(e.target.value)} />
              <input className="input" placeholder="npx -y @org/server   or   https://…/mcp" value={target} onChange={(e) => setTarget(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && add()} />
            </div>
            <div className="save-bar">
              <button className="btn sm" onClick={() => setAdding(false)}>Cancel</button>
              <button className="btn sm primary" onClick={add}>Add</button>
            </div>
          </Row>
        )}
        {!servers.data ? <Loading error={servers.error} /> : servers.data.servers.length === 0 && !adding ? (
          <Row title="No servers yet" desc="Add one, or pick from the directory below." />
        ) : (
          servers.data.servers.map((sv) => (
            <div className="list-item" key={sv.name}>
              <Icon.Plug size={18} />
              <div className="lbl">
                <b>{sv.name} <span className="tag">{sv.transport === 'http' ? 'web' : 'program'}</span> {sv.signed_in && <span className="tag ok">signed in</span>}</b>
                <code>{sv.url ?? [sv.command, ...(sv.args ?? [])].join(' ')}</code>
              </div>
              {sv.transport === 'http' && (sv.signed_in ? (
                <button className="btn sm" disabled={!!busy} onClick={() => void run(['mcp', 'logout', sv.name], 'Signed out')}>Sign out</button>
              ) : (
                <button className="btn sm" disabled={!!busy} onClick={() => void run(['mcp', 'login', sv.name], 'Signed in')}>Sign in</button>
              ))}
              <button className="btn sm danger" disabled={!!busy} onClick={() => void confirmAction(`Remove ${sv.name}?`, 'Remove', true).then((ok) => { if (ok) void run(['mcp', 'remove', sv.name], `Removed ${sv.name}`); })}>Remove</button>
            </div>
          ))
        )}
        {servers.data?.skipped.map((sk, i) => (
          <div className="list-item" key={i}><div className="lbl"><span>Skipped: {sk}</span></div></div>
        ))}
      </Section>
      <Section title="Directory">
        {!dir.data ? <Loading error={dir.error} /> : dir.data.map((c) => (
          <div className="list-item" key={c.name}>
            <div className="lbl">
              <b>{c.title} <span className="tag">{c.category}</span> {c.added && <span className="tag ok">added</span>}</b>
              <span>{c.description}{c.requires ? ` Needs ${c.requires}.` : ''}</span>
            </div>
            {c.docs && <button className="icon-btn sm" title="Docs" onClick={() => void openUrl(c.docs!)}><Icon.External size={14} /></button>}
            {c.added ? (
              <button className="btn sm" disabled={!!busy} onClick={() => void run(['connectors', 'remove', c.name], `Removed ${c.title}`)}>Remove</button>
            ) : (
              <button className="btn sm" disabled={!!busy} onClick={async () => {
                const args = ['connectors', 'add', c.name];
                if (c.name === 'filesystem' || c.name === 'git') {
                  const p = (await openDialog({ directory: true, title: `Folder for ${c.title}` })) as string | null;
                  if (!p) return;
                  args.push('--path', p);
                }
                void run(args, `Added ${c.title}`);
              }}>Add</button>
            )}
          </div>
        ))}
      </Section>
    </Page>
  );
}
