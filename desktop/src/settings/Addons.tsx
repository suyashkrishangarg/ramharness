// The Plugins page: everything that adds to what the agent can do, one tab each.
import { useState } from 'react';
import { openPath } from '@tauri-apps/plugin-opener';
import { joinPath } from '../lib/bridge';
import { type SettingsPage, store, useStore } from '../lib/store';
import { Row } from '../components/common';
import * as Icon from '../components/icons';
import { Menu } from '../components/Menu';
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

/** One line of a list: what it is called, where it is written, and how a message starts that uses it. */
interface Entry { name: string; desc?: string; tag?: string; path?: string | null; use?: string }

const open = (path: string, missing: string) => void openPath(path).catch(() => store.toast(missing, 'error'));

function ListPage<T>({ title, lead, cmd, field, folder, make, entry }: {
  title: string; lead: string; cmd: string; field: string; folder?: string;
  /** What the button says, and the message it starts. */
  make?: [string, string];
  entry: (item: T) => Entry;
}) {
  const s = useStore();
  const q = useCli<Record<string, unknown>>([cmd]);
  const all = ((q.data?.[field] as T[] | undefined) ?? []).map(entry);
  const [filter, setFilter] = useState('');
  const needle = filter.trim().toLowerCase();
  const list = needle ? all.filter((e) => `${e.name} ${e.desc ?? ''} ${e.tag ?? ''}`.toLowerCase().includes(needle)) : all;
  const notes = ((q.data?.notes ?? q.data?.skipped) as unknown[] | undefined) ?? [];
  const what = title.toLowerCase();
  return (
    <Page title={title} lead={lead}>
      <div className="page-tools">
        <input className="input" aria-label={`Search ${what}`} placeholder={`Search ${what}`} value={filter} onChange={(e) => setFilter(e.target.value)} />
        {make && <button className="btn" onClick={() => store.startWith(make[1])}><Icon.Plus size={14} /> {make[0]}</button>}
        <Menu
          title="More"
          align="end"
          items={() => [
            { label: 'Read again', icon: Icon.Retry, run: q.reload },
            !!folder && !!s.home && { label: 'Open your folder', icon: Icon.Folder, run: () => open(joinPath(s.home!, '.ramharness', folder!), `You have none of your own yet. They go in ~/.ramharness/${folder}`) },
          ]}
        >
          <Icon.Dots size={16} />
        </Menu>
      </div>
      <Section>
        {!q.data ? <Loading error={q.error} /> : list.length === 0 ? (
          <Row title={needle ? 'Nothing matches' : `No ${what} yet`} desc={needle ? undefined : s.activeProject ? 'None in this project or in your own folder.' : 'Open a project to see its own.'} />
        ) : (
          list.map((e, i) => (
            <div className="list-item" key={i}>
              <div className="lbl">
                <b>{e.name} {e.tag && <span className="tag">{e.tag}</span>}</b>
                {e.desc && <span title={e.desc}>{e.desc}</span>}
              </div>
              {e.use && <button className="btn sm" onClick={() => store.startWith(e.use!)}>Use in a chat</button>}
              {e.path && <button className="icon-btn sm" title={`Open ${e.path}`} aria-label={`Open the file of ${e.name}`} onClick={() => open(e.path!, 'That file is gone')}><Icon.External size={14} /></button>}
            </div>
          ))
        )}
        {!needle && notes.map((n, i) => (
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
            <ListPage<{ name: string; description: string; dir: string }> key="skills" title="Skills" cmd="skills" field="skills" folder="skills"
              lead="Instructions and scripts the agent loads when a task calls for them. Claude Code skills work unchanged."
              make={['New skill', '/new-skill ']}
              entry={(k) => ({ name: k.name, desc: k.description, path: joinPath(k.dir, 'SKILL.md'), use: `/${k.name} ` })} />
          )}
          {page === 'commands' && (
            <ListPage<{ name: string; description: string; file: string | null }> key="commands" title="Commands" cmd="commands" field="commands" folder="commands"
              lead="Prompts you run with /name. Type / in the message box to use one."
              make={['New command', 'Write a slash command for this project: a file .ramharness/commands/<name>.md with a description in its front matter, then the prompt. $ARGUMENTS stands for what is typed after the name. It should ']}
              entry={(k) => ({ name: `/${k.name}`, desc: k.description.replace(/^./, (c) => c.toUpperCase()), tag: k.file ? undefined : 'built in', path: k.file, use: `/${k.name} ` })} />
          )}
          {page === 'agents' && (
            <ListPage<{ name: string; description?: string; file?: string }> key="agents" title="Subagents" cmd="agents" field="agents" folder="agents"
              lead="Specialists the main agent can hand work to."
              make={['New subagent', 'Write a subagent for this project: a file .ramharness/agents/<name>.md with a name and a description (when to use it) in its front matter, then its instructions. It should ']}
              entry={(k) => ({ name: k.name, desc: k.description, path: k.file, use: `Use the ${k.name} subagent to ` })} />
          )}
          {page === 'hooks' && (
            <ListPage<Record<string, unknown>> key="hooks" title="Hooks" cmd="hooks" field="hooks"
              lead="Commands that run on agent events, set in settings.json (Permissions page). 34 of Claude Code's events are supported."
              entry={(k) => ({ name: String(k.event ?? ''), tag: k.matcher ? String(k.matcher) : undefined, desc: String(k.command ?? k.url ?? JSON.stringify(k)) })} />
          )}
          {page === 'plugins' && <Plugins />}
          {page === 'connectors' && <Connectors />}
        </Titled.Provider>
      </div>
    </div>
  );
}
