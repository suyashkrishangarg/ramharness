// The Plugins page: everything that adds to what the agent can do, one tab each.
import { useState, type ReactNode } from 'react';
import { openPath } from '@tauri-apps/plugin-opener';
import { joinPath } from '../lib/bridge';
import { type SettingsPage, store, useStore } from '../lib/store';
import { Row } from '../components/common';
import * as Icon from '../components/icons';
import { Connectors } from './Connectors';
import { Loading, Page, Section, Titled, useCli } from './parts';
import { Plugins } from './Plugins';

const ADDONS: { id: SettingsPage; label: string }[] = [
  { id: 'plugins', label: 'Plugins' },
  { id: 'connectors', label: 'Connectors' },
  { id: 'skills', label: 'Skills' },
  { id: 'commands', label: 'Commands' },
  { id: 'agents', label: 'Subagents' },
  { id: 'hooks', label: 'Hooks' },
];

function AddonTabs({ page }: { page: SettingsPage }) {
  return (
    <div className="seg addon-tabs">
      {ADDONS.map((a) => (
        <button key={a.id} className={page === a.id ? 'on' : ''} aria-current={page === a.id ? 'page' : undefined} onClick={() => store.openSettings(a.id)}>
          {a.label}
        </button>
      ))}
    </div>
  );
}

function ListPage<T extends Record<string, unknown>>({ title, lead, cmd, field, folder, render }: {
  title: string; lead: string; cmd: string; field: string; folder?: string; render: (item: T) => ReactNode;
}) {
  const s = useStore();
  const q = useCli<Record<string, unknown>>([cmd]);
  const all = (q.data?.[field] as T[] | undefined) ?? [];
  const [filter, setFilter] = useState('');
  const needle = filter.trim().toLowerCase();
  const list = needle ? all.filter((item) => JSON.stringify(item).toLowerCase().includes(needle)) : all;
  const notes = ((q.data?.notes ?? q.data?.skipped) as unknown[] | undefined) ?? [];
  return (
    <Page title={title} lead={lead}>
      <Section
        action={
          <div style={{ display: 'flex', gap: 6, alignItems: 'center', width: '100%' }}>
            {all.length > 0 && <span className="count">{needle ? `${list.length} of ${all.length}` : `${all.length} ${title.toLowerCase()}`}</span>}
            {all.length > 6 && <input className="input sm" placeholder="Filter" value={filter} onChange={(e) => setFilter(e.target.value)} style={{ width: 200 }} />}
            <span style={{ flex: 1 }} />
            {folder && s.home && <button className="btn sm" onClick={() => void openPath(joinPath(s.home, '.ramharness', folder)).catch(() => store.toast(`~/.ramharness/${folder} does not exist yet`))}><Icon.Folder size={13} /> Open folder</button>}
            <button className="icon-btn sm" title="Read again" onClick={q.reload}><Icon.Retry size={13} /></button>
          </div>
        }
      >
        {!q.data ? <Loading error={q.error} /> : list.length === 0 ? (
          <Row title={`No ${title.toLowerCase()} found`} desc={s.activeProject ? 'For this project and your user folder.' : 'Open a project to include its own.'} />
        ) : (
          list.map((item, i) => <div className="list-item" key={i}>{render(item)}</div>)
        )}
        {notes.map((n, i) => (
          <div className="list-item" key={`n${i}`}><div className="lbl"><span>{typeof n === 'string' ? n : JSON.stringify(n)}</span></div></div>
        ))}
      </Section>
    </Page>
  );
}

export function Addons() {
  const page = useStore().addon;
  return (
    <div className="page-view">
      <div className="page-inner page">
        <h1>Plugins</h1>
        <AddonTabs page={page} />
        <Titled.Provider value>
          {page === 'skills' && (
            <ListPage<{ name: string; description: string; dir: string }> title="Skills" cmd="skills" field="skills" folder="skills"
              lead="Instructions and scripts the agent loads when a task calls for them. Claude Code skills work unchanged."
              render={(k) => <div className="lbl"><b>{k.name}</b><span>{k.description}</span><code>{k.dir}</code></div>} />
          )}
          {page === 'commands' && (
            <ListPage<{ name: string; description: string; file: string | null }> title="Commands" cmd="commands" field="commands" folder="commands"
              lead="Slash commands: prompts you run with /name. Type / in the message box to use one."
              render={(k) => <div className="lbl"><b>/{k.name}</b><span>{k.description}</span>{k.file && <code>{k.file}</code>}</div>} />
          )}
          {page === 'agents' && (
            <ListPage<Record<string, unknown>> title="Subagents" cmd="agents" field="agents" folder="agents"
              lead="Specialist agents the main agent can hand work to (.claude/agents and ~/.ramharness/agents)."
              render={(k) => <div className="lbl"><b>{String(k.name)}</b><span>{String(k.description ?? '')}</span>{k.file ? <code>{String(k.file)}</code> : null}</div>} />
          )}
          {page === 'hooks' && (
            <ListPage<Record<string, unknown>> title="Hooks" cmd="hooks" field="hooks"
              lead="Commands that run on agent events, set in settings.json (Permissions page). 34 of Claude Code's events are supported."
              render={(k) => <div className="lbl"><b>{String(k.event ?? '')} {k.matcher ? <span className="tag">{String(k.matcher)}</span> : null}</b><code>{String(k.command ?? k.url ?? JSON.stringify(k))}</code></div>} />
          )}
          {page === 'plugins' && <Plugins />}
          {page === 'connectors' && <Connectors />}
        </Titled.Provider>
      </div>
    </div>
  );
}
