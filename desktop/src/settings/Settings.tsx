import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { openPath, openUrl } from '@tauri-apps/plugin-opener';
import { getVersion } from '@tauri-apps/api/app';
import { joinPath, native } from '../lib/bridge';
import { DEFAULTS, type PermissionMode } from '../lib/settings';
import { type SettingsPage, store, useStore } from '../lib/store';
import type { UpdateState } from '../lib/updater';
import { Row, Switch, confirmAction, useDismiss } from '../components/common';
import { MODES, modelName, providerName } from '../components/Composer';
import * as Icon from '../components/icons';

/** Add-ons share one page, with a tab each. */
const ADDONS: { id: SettingsPage; label: string }[] = [
  { id: 'skills', label: 'Skills' },
  { id: 'commands', label: 'Commands' },
  { id: 'agents', label: 'Subagents' },
  { id: 'hooks', label: 'Hooks' },
  { id: 'plugins', label: 'Plugins' },
];

function AddonTabs({ page }: { page: SettingsPage }) {
  return (
    <div className="seg addon-tabs">
      {ADDONS.map((a) => (
        <button key={a.id} className={page === a.id ? 'on' : ''} onClick={() => store.openSettings(a.id)}>
          {a.label}
        </button>
      ))}
    </div>
  );
}

const NAV: { group: string; items: { id: SettingsPage; label: string; icon: typeof Icon.Gear }[] }[] = [
  {
    group: 'App',
    items: [
      { id: 'general', label: 'General', icon: Icon.Gear },
    ],
  },
  {
    group: 'Agent',
    items: [
      { id: 'models', label: 'Models', icon: Icon.Cpu },
      { id: 'keys', label: 'API keys', icon: Icon.Key },
      { id: 'permissions', label: 'Permissions', icon: Icon.Shield },
      { id: 'memory', label: 'Memory', icon: Icon.Brain },
    ],
  },
  {
    group: 'Extensions',
    items: [
      { id: 'connectors', label: 'Connectors', icon: Icon.Plug },
      { id: 'skills', label: 'Add-ons', icon: Icon.Wand },
    ],
  },
  {
    group: 'System',
    items: [
      { id: 'engine', label: 'Engine', icon: Icon.Terminal },
      { id: 'shortcuts', label: 'Keyboard', icon: Icon.Keyboard },
      { id: 'about', label: 'About', icon: Icon.Info },
    ],
  },
];

function Page({ title, lead, children }: { title: string; lead?: ReactNode; children: ReactNode }) {
  return (
    <>
      <h3>{title}</h3>
      {lead && <p className="lead">{lead}</p>}
      {children}
    </>
  );
}

function Section({ title, children, action, lead }: { title?: string; children: ReactNode; action?: ReactNode; lead?: ReactNode }) {
  return (
    <div className="section">
      {(title || action) && (
        <div style={{ display: 'flex', alignItems: 'center', marginBottom: lead ? 2 : 8 }}>
          {title && <h4 style={{ flex: 1, margin: 0 }}>{title}</h4>}
          {action}
        </div>
      )}
      {lead && <p className="section-lead">{lead}</p>}
      <div className="card">{children}</div>
    </div>
  );
}

function useCli<T>(args: string[], deps: unknown[] = []) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [n, setN] = useState(0);
  useEffect(() => {
    let live = true;
    setError(null);
    store
      .cliJson<T>(args)
      .then((d) => live && setData(d))
      .catch((e) => live && setError(String(e.message ?? e)));
    return () => {
      live = false;
    };
  }, [n, store.activeProject, ...deps]);
  return { data, error, reload: useCallback(() => setN((x) => x + 1), []) };
}

function Loading({ error }: { error: string | null }) {
  return <div className="row"><div className="lbl"><span>{error ? `Could not load: ${error}` : 'Loading…'}</span></div></div>;
}

// ---- pages -----------------------------------------------------------------

function General() {
  const s = useStore();
  const v = s.settings;
  return (
    <Page title="General" lead="How the app looks and behaves.">
      <Section title="Appearance">
        <Row title="Theme" desc="Follow Windows, or choose.">
          <div className="seg">
            {(['system', 'light', 'dark'] as const).map((t) => (
              <button key={t} className={v.theme === t ? 'on' : ''} onClick={() => s.update({ theme: t })}>
                {t === 'system' ? 'System' : t === 'light' ? <><Icon.Sun size={14} /> Light</> : <><Icon.Moon size={14} /> Dark</>}
              </button>
            ))}
          </div>
        </Row>
        <Row title="Text size">
          <div className="seg">
            {[13, 14, 15, 16, 17].map((n) => (
              <button key={n} className={v.fontSize === n ? 'on' : ''} onClick={() => s.update({ fontSize: n })} style={{ fontSize: n - 1 }}>
                Aa
              </button>
            ))}
          </div>
        </Row>
        <Row title="Conversation width">
          <div className="seg">
            {(['narrow', 'normal', 'wide'] as const).map((w) => (
              <button key={w} className={v.chatWidth === w ? 'on' : ''} onClick={() => s.update({ chatWidth: w })}>
                {w[0].toUpperCase() + w.slice(1)}
              </button>
            ))}
          </div>
        </Row>
        <Row title="Reduce motion" desc="Turn off animations.">
          <Switch on={v.reduceMotion} onChange={(x) => s.update({ reduceMotion: x })} />
        </Row>
      </Section>
      <Section title="Chat">
        <Row title="Send with" desc="The other combination adds a new line.">
          <div className="seg">
            <button className={v.sendKey === 'enter' ? 'on' : ''} onClick={() => s.update({ sendKey: 'enter' })}>Enter</button>
            <button className={v.sendKey === 'ctrl-enter' ? 'on' : ''} onClick={() => s.update({ sendKey: 'ctrl-enter' })}>Ctrl+Enter</button>
          </div>
        </Row>
        <Row title="Generative UI" desc="Let the agent answer with interactive charts, tables, choices and forms where they help (OpenUI). Adds about 9k tokens to each request.">
          <Switch on={v.generativeUi} onChange={(x) => s.update({ generativeUi: x })} />
        </Row>
        <Row title="Show tool details" desc="Expand every tool call instead of summarizing it.">
          <Switch on={v.expandTools} onChange={(x) => s.update({ expandTools: x })} />
        </Row>
        <Row title="Show time and tokens" desc="Under each answer.">
          <Switch on={v.showTurnStats} onChange={(x) => s.update({ showTurnStats: x })} />
        </Row>
        <Row title="Notifications" desc="When the app is in the background and the agent finishes or needs you.">
          <Switch on={v.notifyOnDone} onChange={(x) => s.update({ notifyOnDone: x })} />
        </Row>
      </Section>
      <Section title="Reset">
        <Row title="Restore default settings" desc="API keys, projects and chats are kept.">
          <button className="btn sm" onClick={() => void confirmAction('Restore every setting to its default?', 'Reset', true).then((ok) => ok && s.update({ ...DEFAULTS, enginePath: v.enginePath }))}>
            Restore
          </button>
        </Row>
      </Section>
    </Page>
  );
}

function JsonFile({ path, title, desc, template }: { path: string; title: string; desc: ReactNode; template: string }) {
  const [text, setText] = useState<string | null>(null);
  const [saved, setSaved] = useState('');
  const [err, setErr] = useState('');
  useEffect(() => {
    void native.readText(path).then((t) => {
      setText(t ?? '');
      setSaved(t ?? '');
    });
  }, [path]);
  const save = async () => {
    try {
      if (text!.trim()) JSON.parse(text!);
      await native.writeText(path, text!);
      setSaved(text!);
      setErr('');
      store.toast('Saved. Engines restart when idle.', 'ok');
      void store.restartIdleEngines();
    } catch (e) {
      setErr(String((e as Error).message ?? e));
    }
  };
  if (text === null) return null;
  return (
    <Section title={title}>
      <Row stack title={<code style={{ fontFamily: 'var(--mono)', fontSize: 12.5 }}>{path}</code>} desc={desc}>
        <textarea className="textarea" rows={10} value={text} placeholder={template} onChange={(e) => setText(e.target.value)} spellCheck={false} />
        {err && <div className="stat-del" style={{ fontSize: 12.5 }}>{err}</div>}
        <div className="save-bar">
          {!text && <button className="btn sm" onClick={() => setText(template)}>Start from an example</button>}
          <button className="btn sm" onClick={() => void openPath(path).catch(() => store.toast('The file does not exist yet.'))}>Open in editor</button>
          <button className="btn sm primary" disabled={text === saved} onClick={() => void save()}>Save</button>
        </div>
      </Row>
    </Section>
  );
}

function DefaultModel() {
  const s = useStore();
  const v = s.settings;
  const known = v.favoriteModels.includes(v.defaultModel) || !v.defaultModel;
  const [custom, setCustom] = useState(!known);
  const label = (m: string) => {
    const r = s.readiness(m);
    const note = r === 'missing' ? ' (needs a key)' : r === 'local' ? ' (on this computer)' : '';
    return `${modelName(m)} · ${providerName(m)}${note}`;
  };
  return (
    <div style={{ display: 'grid', gap: 8, justifyItems: 'end' }}>
      <select
        className="select"
        value={custom ? '__custom' : v.defaultModel}
        onChange={(e) => {
          if (e.target.value === '__custom') return setCustom(true);
          setCustom(false);
          s.update({ defaultModel: e.target.value });
        }}
      >
        {!v.defaultModel && <option value="">{label(s.engineDefault)} (engine default)</option>}
        {v.favoriteModels.map((m) => <option key={m} value={m}>{label(m)}</option>)}
        <option value="__custom">Other model…</option>
      </select>
      {custom && (
        <input
          className="input"
          autoFocus
          defaultValue={v.defaultModel}
          placeholder="provider:model, e.g. ollama:qwen3.5:4b"
          onBlur={(e) => s.update({ defaultModel: e.target.value.trim() })}
          onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
        />
      )}
    </div>
  );
}

function Models() {
  const s = useStore();
  const v = s.settings;
  const [fav, setFav] = useState(v.favoriteModels.join('\n'));
  const styles = useCli<{ selected: string; styles: { name: string; description: string; source: string }[] }>(['output-styles']);
  return (
    <Page title="Models" lead="Which model new chats use, and how the agent works with it.">
      <Section title="Default">
        <Row title="Model for new chats" desc="Each chat can switch from the message box.">
          <DefaultModel />
        </Row>
        <Row title="Agent profile" desc="Standard has file tools; minimal has one shell tool; chat has no tools.">
          <select className="select" value={v.profile} onChange={(e) => s.update({ profile: e.target.value as typeof v.profile })}>
            <option value="standard">Standard</option>
            <option value="minimal">Minimal</option>
            <option value="chat">Chat only</option>
          </select>
        </Row>
        <Row title="Context window" desc="Tokens the model takes. Older tool output is cleared near the limit. Default 128000.">
          <input className="input" inputMode="numeric" value={v.contextWindow} placeholder="128000" onChange={(e) => s.update({ contextWindow: e.target.value.replace(/\D/g, '') })} />
        </Row>
        <Row title="Output style" desc="How the agent writes its replies.">
          <select className="select" value={v.outputStyle} onChange={(e) => s.update({ outputStyle: e.target.value })}>
            <option value="">From settings ({styles.data?.selected ?? 'default'})</option>
            {styles.data?.styles.map((st) => (
              <option key={st.name} value={st.name}>{st.name} — {st.description}</option>
            ))}
          </select>
        </Row>
      </Section>
      <Section title="Models in the picker">
        <Row stack title="One per line, as provider:model" desc="These show in the message box's model menu, for example ollama:qwen3.5:4b.">
          <textarea className="textarea" rows={7} value={fav} onChange={(e) => setFav(e.target.value)} spellCheck={false} />
          <div className="save-bar">
            <button className="btn sm" onClick={() => setFav(DEFAULTS.favoriteModels.join('\n'))}>Defaults</button>
            <button
              className="btn sm primary"
              onClick={() => {
                s.update({ favoriteModels: fav.split('\n').map((x) => x.trim()).filter(Boolean) });
                s.toast('Saved', 'ok');
              }}
            >
              Save
            </button>
          </div>
        </Row>
      </Section>
      {s.home && (
        <JsonFile
          path={joinPath(s.home, '.ramharness', 'routing.json')}
          title="Routing file"
          desc="Default route, fallbacks, a summarizer model and names for subagent models. The terminal reads the same file."
          template={JSON.stringify({ schema: 'ramharness.routing.v1', default: 'gemini:gemini-3.5-flash-lite', fallbacks: ['ollama:qwen3.5:4b'], models: { haiku: 'gemini:gemini-3.5-flash-lite' } }, null, 2)}
        />
      )}
    </Page>
  );
}

const KEYS: { name: string; provider: string; url?: string; base?: string }[] = [
  { name: 'GEMINI_API_KEY', provider: 'Google Gemini', url: 'https://aistudio.google.com/apikey', base: 'RAMHARNESS_GEMINI_BASE_URL' },
  { name: 'OPENAI_API_KEY', provider: 'OpenAI', url: 'https://platform.openai.com/api-keys', base: 'RAMHARNESS_OPENAI_BASE_URL' },
  { name: 'OPENROUTER_API_KEY', provider: 'OpenRouter', url: 'https://openrouter.ai/keys', base: 'RAMHARNESS_OPENROUTER_BASE_URL' },
  { name: 'NVIDIA_API_KEY', provider: 'NVIDIA NIM', url: 'https://build.nvidia.com', base: 'RAMHARNESS_NIM_BASE_URL' },
  { name: 'RAMHARNESS_COMPATIBLE_API_KEY', provider: 'Any OpenAI-compatible server', base: 'RAMHARNESS_COMPATIBLE_BASE_URL' },
];

function KeyRow({ k, stored, inEnv, onChange }: { k: (typeof KEYS)[number]; stored: boolean; inEnv: boolean; onChange: () => void }) {
  const [val, setVal] = useState('');
  const save = async (value: string) => {
    try {
      await native.secretSet(k.name, value);
      setVal('');
      onChange();
      void store.refreshKeys();
      store.toast(value ? `${k.provider} key saved` : `${k.provider} key removed`, 'ok');
      void store.restartIdleEngines();
    } catch (e) {
      store.toast(String(e), 'error');
    }
  };
  return (
    <Row
      title={<span>{k.provider} {stored ? <span className="tag ok">Saved</span> : inEnv ? <span className="tag">From environment</span> : null}</span>}
      desc={<><code style={{ fontFamily: 'var(--mono)' }}>{k.name}</code>{k.url && <> · <a href="#" onClick={(e) => { e.preventDefault(); void openUrl(k.url!); }}>get a key</a></>}</>}
    >
      <input className="input" type="password" autoComplete="off" placeholder={stored ? '••••••••  (replace)' : 'Paste key'} value={val} onChange={(e) => setVal(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && val && void save(val)} style={{ width: 200 }} />
      <button className="btn sm primary" disabled={!val} onClick={() => void save(val)}>Save</button>
      {stored && <button className="btn sm danger" onClick={() => void save('')}>Remove</button>}
    </Row>
  );
}

function Keys() {
  const s = useStore();
  const [stored, setStored] = useState<Record<string, boolean>>({});
  const [env, setEnv] = useState<Record<string, boolean>>({});
  const [advanced, setAdvanced] = useState(false);
  const load = useCallback(() => {
    void native.secretStatus().then(setStored);
    void native.envPresent(KEYS.map((k) => k.name)).then(setEnv);
  }, []);
  useEffect(load, [load]);
  return (
    <Page title="API keys" lead="Keys are kept in Windows Credential Manager, never in a file, and handed only to the engine this app starts. Local providers (raminfer, Ollama) need none.">
      <Section>
        {KEYS.map((k) => (
          <KeyRow key={k.name} k={k} stored={!!stored[k.name]} inEnv={!!env[k.name]} onChange={load} />
        ))}
      </Section>
      <button className="btn sm ghost" style={{ marginTop: 4 }} onClick={() => setAdvanced(!advanced)}>
        <Icon.ChevronDown size={13} style={{ transform: advanced ? 'none' : 'rotate(-90deg)' }} /> Custom server addresses
      </button>
      {advanced && <Section>
        {KEYS.filter((k) => k.base).map((k) => (
          <Row key={k.base} title={k.provider} desc={<code style={{ fontFamily: 'var(--mono)' }}>{k.base}</code>}>
            <input
              className="input"
              placeholder="default"
              defaultValue={s.settings.env[k.base!] ?? ''}
              onBlur={(e) => s.update({ env: { ...s.settings.env, [k.base!]: e.target.value.trim() } })}
            />
          </Row>
        ))}
        <Row title="Ollama" desc={<code style={{ fontFamily: 'var(--mono)' }}>RAMHARNESS_OLLAMA_BASE_URL</code>}>
          <input className="input" placeholder="http://127.0.0.1:11434/v1" defaultValue={s.settings.env.RAMHARNESS_OLLAMA_BASE_URL ?? ''} onBlur={(e) => s.update({ env: { ...s.settings.env, RAMHARNESS_OLLAMA_BASE_URL: e.target.value.trim() } })} />
        </Row>
      </Section>}
    </Page>
  );
}

function Permissions() {
  const s = useStore();
  const v = s.settings;
  const rules = useCli<{ rules: { decision?: string; rule?: string; source?: string; entry?: string }[]; notes: string[] }>(['permissions']);
  return (
    <Page title="Permissions" lead="What the agent may do without asking. Each chat can change its mode from the composer.">
      {s.projects.length > 0 && (
        <Section title="Trusted folders" lead="In a trusted folder the agent may run commands, such as tests and builds, and load the project's hooks, plugins and connectors.">
          {s.projects.map((p) => (
            <Row key={p.path} title={p.name} desc={p.path}>
              <Switch on={p.trusted === true} onChange={(x) => void s.setTrust(p.path, x)} />
            </Row>
          ))}
        </Section>
      )}
      <Section title="New chats">
        <Row title="Mode" desc={MODES.find((m) => m.id === v.permissionMode)?.desc}>
          <select className="select" value={v.permissionMode} onChange={(e) => s.update({ permissionMode: e.target.value as PermissionMode })}>
            {MODES.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
          </select>
        </Row>
        <Row title="Plan first" desc="New chats start in plan mode: read, then propose.">
          <Switch on={v.planByDefault} onChange={(x) => s.update({ planByDefault: x })} />
        </Row>
        <Row title="Network" desc="Let commands, web fetch and web search use the internet.">
          <Switch on={v.allowNetwork} onChange={(x) => s.update({ allowNetwork: x })} />
        </Row>
        <Row title="Computer use" desc="Offer a tool that takes screenshots and uses the mouse and keyboard on this desktop, outside the sandbox.">
          <Switch on={v.computerUse} onChange={(x) => s.update({ computerUse: x })} />
        </Row>
        <Row title="Browser" desc="Offer a tool that drives the ego lite browser on this computer, outside the sandbox. Needs ego lite installed and the network on.">
          <Switch on={v.browser} onChange={(x) => s.update({ browser: x })} />
        </Row>
        <Row title="Images for every model" desc="Offer the image viewer even when the model's name does not say it reads images.">
          <Switch on={v.vision} onChange={(x) => s.update({ vision: x })} />
        </Row>
        <Row title="Checkpoints" desc="Snapshot files before each turn changes them, so a turn can be undone.">
          <Switch on={v.checkpoints} onChange={(x) => s.update({ checkpoints: x })} />
        </Row>
      </Section>
      <Section title="Tool rules for this app">
        <Row title="Always allow" desc={<>Claude Code's form, separated by commas: <code>Bash(git log:*), Read</code></>}>
          <input className="input" defaultValue={v.allowedTools} onBlur={(e) => s.update({ allowedTools: e.target.value })} />
        </Row>
        <Row title="Never allow" desc={<>A bare name removes the tool: <code>web_fetch, Bash(rm:*)</code></>}>
          <input className="input" defaultValue={v.disallowedTools} onBlur={(e) => s.update({ disallowedTools: e.target.value })} />
        </Row>
      </Section>
      <Section title="Rules from settings files" action={<button className="btn sm ghost" onClick={rules.reload}><Icon.Retry size={13} /></button>}>
        {!rules.data ? <Loading error={rules.error} /> : rules.data.rules.length === 0 ? (
          <Row title="No rules" desc="Add allow, ask and deny lists under permissions in settings.json below." />
        ) : (
          rules.data.rules.map((r, i) => (
            <div className="list-item" key={i}>
              <div className="lbl">
                <b><span className="tag">{String(r.decision ?? '')}</span> {String(r.rule ?? r.entry ?? JSON.stringify(r))}</b>
                {r.source && <code>{String(r.source)}</code>}
              </div>
            </div>
          ))
        )}
      </Section>
      {s.home && (
        <JsonFile
          path={joinPath(s.home, '.ramharness', 'settings.json')}
          title="Your settings.json"
          desc="Permissions, hooks, outputStyle and statusLine for every project. Projects can add their own .ramharness/settings.json."
          template={JSON.stringify({ permissions: { allow: ['Read', 'Bash(git status:*)'], ask: [], deny: ['Bash(rm -rf:*)'], defaultMode: 'default' } }, null, 2)}
        />
      )}
    </Page>
  );
}

interface McpServer { name: string; transport: string; url?: string; command?: string[] | string; signed_in?: boolean }
interface Connector { name: string; title: string; description: string; category: string; transport: string; auth: string; added: boolean; requires: string | null; docs?: string }

function Connectors() {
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
                <b>{sv.name} <span className="tag">{sv.transport}</span> {sv.signed_in && <span className="tag ok">signed in</span>}</b>
                <code>{sv.url ?? (Array.isArray(sv.command) ? sv.command.join(' ') : sv.command)}</code>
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
              <button className="btn sm primary" disabled={!!busy} onClick={async () => {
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
            <button className="btn sm ghost" onClick={q.reload}><Icon.Retry size={13} /></button>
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

function Memory() {
  const s = useStore();
  const v = s.settings;
  const p = s.activeProject;
  return (
    <Page title="Memory" lead="What the agent knows before you say anything. AGENTS.md (and CLAUDE.md) files are read from the project root down, then the project's memory file.">
      <Section title="Auto memory">
        <Row title="Let the agent keep notes" desc="It saves what it learns about a project with its memory tool, under ~/.ramharness/projects.">
          <Switch on={v.autoMemory} onChange={(x) => s.update({ autoMemory: x })} />
        </Row>
      </Section>
      {p ? (
        <>
          <TextFile path={joinPath(p, 'AGENTS.md')} title="Project instructions (AGENTS.md)" desc="Shared with everyone who works on the project. Commit it." />
          <TextFile path={joinPath(p, '.ramharness', 'memory.md')} title="Project memory (.ramharness/memory.md)" desc="Notes for this project on this machine." />
        </>
      ) : (
        <Section><Row title="Open a project" desc="Its instruction and memory files show here." /></Section>
      )}
      <Section title="Extra instructions for every chat">
        <Row stack title="Added to the system prompt" desc="Applies to chats this app starts.">
          <textarea className="textarea" rows={5} defaultValue={v.appendSystemPrompt} onBlur={(e) => s.update({ appendSystemPrompt: e.target.value })} placeholder="e.g. Reply in British English. Prefer small commits." />
        </Row>
      </Section>
    </Page>
  );
}

function TextFile({ path, title, desc }: { path: string; title: string; desc: string }) {
  const [text, setText] = useState<string | null>(null);
  const [saved, setSaved] = useState('');
  useEffect(() => {
    void native.readText(path).then((t) => {
      setText(t ?? '');
      setSaved(t ?? '');
    });
  }, [path]);
  if (text === null) return null;
  return (
    <Section title={title}>
      <Row stack title={<code style={{ fontFamily: 'var(--mono)', fontSize: 12.5 }}>{path}</code>} desc={desc}>
        <textarea className="textarea" rows={9} value={text} onChange={(e) => setText(e.target.value)} placeholder="Empty" />
        <div className="save-bar">
          <button className="btn sm primary" disabled={text === saved} onClick={async () => {
            await native.writeText(path, text);
            setSaved(text);
            store.toast('Saved', 'ok');
          }}>Save</button>
        </div>
      </Row>
    </Section>
  );
}

function Engine() {
  const s = useStore();
  const v = s.settings;
  const [version, setVersion] = useState('');
  const [doctor, setDoctor] = useState('');
  const [envText, setEnvText] = useState(Object.entries(v.env).filter(([, x]) => x).map(([k, x]) => `${k}=${x}`).join('\n'));
  useEffect(() => {
    if (!s.exe) return;
    void native.cli(s.exe, ['version'], undefined, {}).then((o) => setVersion(o.stdout.trim() || o.stderr.trim()));
  }, [s.exe]);
  return (
    <Page title="Engine" lead="The app runs the ramharness engine in the background, one per open project.">
      <Section title="Location">
        <Row title="ramharness executable" desc={s.exe ? <>Using <code className="path">{s.exe}</code>{version && <> · {version.split('\n')[0]}</>}</> : 'Not found. Install ramharness or choose the file.'}>
          <input className="input" placeholder="detect automatically" value={v.enginePath} onChange={(e) => s.update({ enginePath: e.target.value })} />
          <button className="btn sm" onClick={async () => {
            const f = (await openDialog({ title: 'ramharness executable', filters: [{ name: 'Program', extensions: ['exe', ''] }] })) as string | null;
            if (f) s.update({ enginePath: f });
          }}>Browse</button>
        </Row>
        <Row title="Restart engines" desc="Applies changed settings now. Running turns are not interrupted.">
          <button className="btn sm" onClick={() => void s.restartIdleEngines().then(() => { if (s.activeProject) void s.ensureEngine(s.activeProject).catch(() => undefined); })}>Restart</button>
        </Row>
      </Section>
      <Section title="Behaviour">
        <Row title="Step budget" desc="Most model calls in one turn. Empty uses the profile's budget.">
          <input className="input" inputMode="numeric" value={v.maxSteps} placeholder="profile default" onChange={(e) => s.update({ maxSteps: e.target.value.replace(/\D/g, '') })} />
        </Row>
        <Row title="Agent teams" desc="Let the agent start teammates that work in parallel (experimental).">
          <Switch on={v.agentTeams} onChange={(x) => s.update({ agentTeams: x })} />
        </Row>
      </Section>
      <Section title="Environment">
        <Row stack title="Extra variables for the engine" desc="One KEY=value per line. Keys belong in API keys, not here.">
          <textarea className="textarea" rows={4} value={envText} onChange={(e) => setEnvText(e.target.value)} spellCheck={false} />
          <div className="save-bar">
            <button className="btn sm primary" onClick={() => {
              const env: Record<string, string> = {};
              for (const line of envText.split('\n')) {
                const i = line.indexOf('=');
                if (i > 0) env[line.slice(0, i).trim()] = line.slice(i + 1).trim();
              }
              s.update({ env });
              s.toast('Saved', 'ok');
            }}>Save</button>
          </div>
        </Row>
      </Section>
      <Section title="Diagnostics" action={<button className="btn sm" onClick={async () => {
        setDoctor('Running…');
        const o = await s.cli(['doctor']);
        setDoctor((o.stdout + o.stderr).trim());
      }}>Run doctor</button>}>
        {doctor ? <pre className="pre-out" style={{ border: 0, borderRadius: 16 }}>{doctor}</pre> : <Row title="Sandbox, shell and provider checks" desc="Run the doctor to see what works on this machine." />}
      </Section>
      {s.engineError && (
        <Section title="Last error"><pre className="pre-out" style={{ border: 0 }}>{s.engineError}</pre></Section>
      )}
    </Page>
  );
}

const SHORTCUTS: [string, string][] = [
  ['Ctrl+N', 'New chat'],
  ['Ctrl+K', 'Search chats and commands'],
  ['Ctrl+,', 'Settings'],
  ['Ctrl+B', 'Show or hide the sidebar'],
  ['Ctrl+O', 'Open a project folder'],
  ['Ctrl+Shift+E', 'Changes panel'],
  ['Ctrl+Shift+F', 'Files panel'],
  ['Enter', 'Send (or steer a running turn)'],
  ['Shift+Enter', 'New line'],
  ['Shift+Tab', 'Toggle plan mode'],
  ['Esc', 'Stop the running turn'],
  ['↑ in an empty box', 'Recall your last message'],
  ['@', 'Mention a file'],
  ['/', 'Commands'],
  ['Alt+Y / Alt+N', 'Allow or deny an approval'],
];

function Shortcuts() {
  return (
    <Page title="Keyboard" lead="Everything has a key.">
      <Section>
        {SHORTCUTS.map(([k, d]) => (
          <Row key={k} title={d}><span className="kbd" style={{ fontSize: 12 }}>{k}</span></Row>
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
    case 'ready': return `Version ${state.version} is downloaded. Restart to install it.`;
    case 'installing': return `Installing version ${state.version}…`;
    case 'error': return `Could not check for updates: ${state.message}`;
  }
}

function About() {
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
        <div style={{ width: 72, height: 72, borderRadius: 20, background: 'var(--ink)', color: 'var(--on-ink)', display: 'grid', placeItems: 'center' }}>
          <Icon.Mark size={46} />
        </div>
        <div>
          <div style={{ font: '600 22px var(--display)', letterSpacing: '-0.02em' }}>ramharness</div>
          <div className="muted">Desktop {version || '(version unknown)'} · a model-agnostic coding agent</div>
        </div>
      </div>
      <Section>
        <Row title="Updates" desc={updateText(u)}>
          {u.phase === 'ready' ? (
            <button className="btn sm primary" disabled={s.anyBusy()} title={s.anyBusy() ? 'Waits until the running turn finishes' : undefined} onClick={() => void s.restartToUpdate()}>
              {s.anyBusy() ? 'After this turn' : 'Restart to update'}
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

export function Settings() {
  const s = useStore();
  const page = s.settingsPage;
  const ref = useDismiss<HTMLDivElement>(!!page, () => s.openSettings(null));
  if (!page) return null;
  return (
    <div className="overlay">
      <div className="modal settings" ref={ref} role="dialog" aria-label="Settings">
        <nav>
          <h2>Settings</h2>
          {NAV.map((g) => (
            <div key={g.group}>
              <div className="nav-label">{g.group}</div>
              {g.items.map((it) => (
                <button key={it.id} className={page === it.id || (it.id === 'skills' && ADDONS.some((a) => a.id === page)) ? 'on' : ''} onClick={() => s.openSettings(it.id)}>
                  <it.icon size={16} /> {it.label}
                </button>
              ))}
            </div>
          ))}
        </nav>
        <div className="page">
          <button className="icon-btn close" title="Close (Esc)" onClick={() => s.openSettings(null)}>
            <Icon.X size={17} />
          </button>
          {page === 'general' && <General />}
          {page === 'models' && <Models />}
          {page === 'keys' && <Keys />}
          {page === 'permissions' && <Permissions />}
          {page === 'connectors' && <Connectors />}
          {page === 'memory' && <Memory />}
          {page === 'engine' && <Engine />}
          {page === 'shortcuts' && <Shortcuts />}
          {page === 'about' && <About />}
          {ADDONS.some((a) => a.id === page) && <AddonTabs page={page} />}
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
          {page === 'plugins' && (
            <ListPage<Record<string, unknown>> title="Plugins" cmd="plugins" field="plugins" folder="plugins"
              lead="Bundles of commands, agents, skills, hooks and servers in Claude Code's plugin format, from ~/.ramharness/plugins."
              render={(k) => <div className="lbl"><b>{String(k.name)}</b><span>{String(k.description ?? '')}</span>{k.dir ? <code>{String(k.dir)}</code> : null}</div>} />
          )}
        </div>
      </div>
    </div>
  );
}
