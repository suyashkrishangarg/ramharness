// Providers: keys for the built-in ones, and servers people add themselves.

import { useCallback, useEffect, useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { native } from '../lib/bridge';
import { type ProviderInfo, providerOf } from '../lib/models';
import { PROVIDER_KEYS, store, useStore } from '../lib/store';
import { Row, confirmAction } from '../components/common';
import * as Icon from '../components/icons';
import { ChatGpt } from './ChatGpt';
import { Page, Section, failure } from './parts';

export interface BuiltIn { name: string; provider: string; url?: string; base?: string; what?: string }
export const KEYS: BuiltIn[] = [
  { name: 'NVIDIA_API_KEY', provider: 'NVIDIA', url: 'https://build.nvidia.com', what: 'Free to try, with a limit per minute.', base: 'RAMHARNESS_NIM_BASE_URL' },
  { name: 'GEMINI_API_KEY', provider: 'Google Gemini', url: 'https://aistudio.google.com/apikey', what: 'Has a free level. Google may use what you send there.', base: 'RAMHARNESS_GEMINI_BASE_URL' },
  { name: 'OPENAI_API_KEY', provider: 'OpenAI', url: 'https://platform.openai.com/api-keys', what: 'You pay for what you use.', base: 'RAMHARNESS_OPENAI_BASE_URL' },
  { name: 'OPENROUTER_API_KEY', provider: 'OpenRouter', url: 'https://openrouter.ai/keys', what: 'Some models are free, with a limit per day.', base: 'RAMHARNESS_OPENROUTER_BASE_URL' },
];
/** Services `web_search` asks when the ones without a key find nothing (`web_search::KEYED`). */
const SEARCH: BuiltIn[] = [
  { name: 'TINYFISH_API_KEY', provider: 'TinyFish', url: 'https://agent.tinyfish.ai', what: 'A number of free searches each day.' },
  { name: 'JINA_API_KEY', provider: 'Jina', url: 'https://jina.ai/api-key', what: 'Also raises the limit for pages that need JavaScript.' },
  { name: 'TAVILY_API_KEY', provider: 'Tavily', url: 'https://app.tavily.com', what: 'A number of free searches each month.' },
  { name: 'EXA_API_KEY', provider: 'Exa', url: 'https://dashboard.exa.ai/api-keys', what: 'Asked first. A key raises its limit.' },
  { name: 'FIRECRAWL_API_KEY', provider: 'Firecrawl', url: 'https://www.firecrawl.dev/app/api-keys', what: 'Asked last. A key raises its limit.' },
];
/** The single "compatible" server of versions before 0.4, shown where it is in use. */
const OLD: BuiltIn = { name: 'RAMHARNESS_COMPATIBLE_API_KEY', provider: 'Compatible server', base: 'RAMHARNESS_COMPATIBLE_BASE_URL' };

/** Known servers, to fill the form with. */
const PRESETS: [string, string][] = [
  ['Anthropic', 'https://api.anthropic.com/v1'],
  ['DeepSeek', 'https://api.deepseek.com/v1'],
  ['Groq', 'https://api.groq.com/openai/v1'],
  ['Mistral', 'https://api.mistral.ai/v1'],
  ['Together', 'https://api.together.xyz/v1'],
  ['xAI', 'https://api.x.ai/v1'],
  ['LM Studio', 'http://127.0.0.1:1234/v1'],
];

/** A provider's name in routes, from what people call it. */
export function slug(title: string): string {
  return title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^[^a-z]+|-+$/g, '').slice(0, 32).replace(/-+$/, '');
}

/** The variable the engine reads an added provider's key from (`custom::key_variable`). */
export function keyVariable(name: string): string {
  return `RAMHARNESS_${name.toUpperCase().replace(/-/g, '_')}_API_KEY`;
}

/** What went wrong, to follow "it". */
const why = (error: string) => (error === 'not running' ? 'is not running' : error);

/** Saves a key once its provider takes it. A refused one is not kept: some providers list their models
 * for any key, so it would only show in the first chat. */
export async function saveKey(name: string, provider: string, key: string): Promise<void> {
  const before = (await native.secretList(name)).length;
  await native.secretAdd(name, key.trim());
  const family = Object.keys(PROVIDER_KEYS).find((p) => PROVIDER_KEYS[p] === name);
  if (family) {
    // Offline the key is kept: the model list then says what is wrong.
    const asked = await store.cliJson<{ providers: ProviderInfo[] }>(['models', family], true).catch(() => null);
    const refused = asked?.providers[0]?.refused ?? [];
    const kept = await native.secretList(name);
    if (kept.length > before && refused.includes(kept[kept.length - 1])) {
      await native.secretDrop(name, kept.length - 1);
      throw new Error(`${provider} does not accept this key. Check that you copied all of it.`);
    }
  }
  await store.refreshKeys();
  void store.renewEngines();
  await store.loadCatalog();
}

/** The saved keys of one provider: add, see and remove. With several, the engine moves to the next
 * when one is at its limit. */
function Keys({ name, provider, onChange }: { name: string; provider: string; onChange: () => void }) {
  const [saved, setSaved] = useState<string[]>([]);
  const [val, setVal] = useState('');
  // The box shows once it is asked for: a page of empty boxes reads like a form to fill in.
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const load = useCallback(() => void native.secretList(name).then(setSaved, () => setSaved([])), [name]);
  useEffect(load, [load]);
  const after = (said: string) => {
    load();
    onChange();
    void store.refreshKeys().then(() => store.loadCatalog());
    void store.renewEngines();
    store.toast(said, 'ok');
  };
  const drop = (at: number) => native.secretDrop(name, at).then(() => after(`${provider} key removed`), (e) => store.toast(String(e), 'error'));
  const add = async () => {
    if (!val.trim() || busy) return;
    setBusy(true);
    try {
      await saveKey(name, provider, val);
      load();
      onChange();
      store.toast(saved.length ? `Another ${provider} key added` : `${provider} key saved`, 'ok');
      setVal('');
      setAdding(false);
    } catch (e) {
      store.toast(String((e as Error).message ?? e), 'error');
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="keys">
      {saved.map((end, i) => (
        <span key={i} className="key-chip">
          <code>••••{end}</code>
          <button className="icon-btn sm" title={`Remove ${saved.length > 1 ? 'this key' : `the ${provider} key`}`} onClick={() => void drop(i)}><Icon.X size={12} /></button>
        </span>
      ))}
      {!adding ? (
        <button className="btn sm" aria-label={`Add a key for ${provider}`} onClick={() => setAdding(true)}><Icon.Plus size={13} /> {saved.length ? 'Another key' : 'Add key'}</button>
      ) : <>
      <input className="input" type="password" autoComplete="off" autoFocus onBlur={() => !val.trim() && setAdding(false)} aria-label={`${provider} key`} placeholder={saved.length ? 'Add another key' : 'Paste key'} value={val} onChange={(e) => setVal(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && void add()} />
      <button className={`btn sm ${val ? 'primary' : ''}`} disabled={!val.trim() || busy} onClick={() => void add()}>{busy ? 'Checking…' : saved.length ? 'Add' : 'Save'}</button>
      </>}
    </div>
  );
}

function KeyRow({ k, stored, inEnv, onChange }: { k: BuiltIn; stored: boolean; inEnv: boolean; onChange: () => void }) {
  return (
    <Row
      title={<span>{k.provider} {stored ? <span className="tag ok">Saved</span> : inEnv ? <span className="tag">From environment</span> : null}</span>}
      desc={<>{k.what} {k.url ? <a href="#" onClick={(e) => { e.preventDefault(); void openUrl(k.url!); }}>Get a key</a> : <code>{k.name}</code>}</>}
    >
      <Keys name={k.name} provider={k.provider} onChange={onChange} />
    </Row>
  );
}

/** Adds a server, or changes `of`. It is asked for its models at once, so a wrong address or key
 * shows here and not in the first chat. */
function ServerForm({ of, onDone }: { of?: ProviderInfo; onDone: () => void }) {
  const [title, setTitle] = useState(of?.title ?? '');
  const [url, setUrl] = useState(of?.base_url ?? '');
  const [key, setKey] = useState('');
  const [models, setModels] = useState(of?.added?.join(', ') ?? '');
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState('');
  const [saved, setSaved] = useState(false);
  const name = of?.name ?? slug(title);
  const save = async () => {
    setBusy(true);
    setSaid('');
    try {
      const own = models.split(/[\s,]+/).filter(Boolean);
      const out = await store.cli(['providers', 'add', name, '--url', url.trim(), '--title', title.trim(), ...own.flatMap((m) => ['--model', m])]);
      if (out.code !== 0) return setSaid(failure(out).replace(`${name}: `, ''));
      setSaved(true);
      if (key.trim()) await native.secretAdd(keyVariable(name), key.trim());
      const [found] = (await store.cliJson<{ providers: ProviderInfo[] }>(['models', name], true)).providers;
      void store.renewEngines();
      await store.loadCatalog();
      if (found?.error && !own.length) return setSaid(`Saved, but it ${why(found.error)}. Check the key and the address, or type the names of its models.`);
      store.toast(`${title.trim()} is ready with ${found?.models.length ?? 0} models`, 'ok');
      onDone();
    } catch (e) {
      setSaid(String((e as Error).message ?? e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form className="server-form" onSubmit={(e) => { e.preventDefault(); if (name && url.trim() && !busy) void save(); }}>
      {!of && (
        <div className="presets">
          {PRESETS.map(([label, address]) => (
            <button type="button" key={label} className="btn sm" onClick={() => { setTitle(label); setUrl(address); }}>{label}</button>
          ))}
        </div>
      )}
      <label><span>Name</span><input className="input" autoFocus placeholder="My server" value={title} onChange={(e) => setTitle(e.target.value)} /></label>
      <label><span>Address</span><input className="input" placeholder="https://api.example.com/v1" value={url} onChange={(e) => setUrl(e.target.value)} /></label>
      <label><span>{of ? 'New key' : 'Key'}</span><input className="input" type="password" autoComplete="off" placeholder={of ? 'Added to the saved ones' : 'Not needed for most local servers'} value={key} onChange={(e) => setKey(e.target.value)} /></label>
      <label><span>Models</span><input className="input" placeholder="Only if the server does not list them" value={models} onChange={(e) => setModels(e.target.value)} /></label>
      {said && <p className="server-said" role="alert">{said}</p>}
      <div className="save-bar">
        <button type="button" className="btn sm" onClick={onDone}>{saved ? 'Close' : 'Cancel'}</button>
        <button type="submit" className="btn sm primary" disabled={!name || !url.trim() || busy}>{busy ? 'Asking it for its models…' : of ? 'Save' : 'Add'}</button>
      </div>
    </form>
  );
}

export function Providers() {
  const s = useStore();
  const [stored, setStored] = useState<Record<string, boolean>>({});
  const [env, setEnv] = useState<Record<string, boolean>>({});
  const [form, setForm] = useState<string | null>(null);
  const [advanced, setAdvanced] = useState(false);
  const servers = s.catalog.filter((p) => p.title);
  const load = useCallback(() => {
    void native.secretStatus().then(setStored);
    void native.envPresent([...KEYS, OLD, ...SEARCH].map((k) => k.name)).then(setEnv);
  }, []);
  useEffect(load, [load, s.catalogAt]);
  useEffect(() => void s.loadCatalog(60_000), []);
  const old = stored[OLD.name] || env[OLD.name] || !!s.settings.env[OLD.base!];
  const builtIn = old ? [...KEYS, OLD] : KEYS;
  const remove = async (p: ProviderInfo) => {
    if (!(await confirmAction(`Remove ${p.title}? Its address and saved key are deleted from this computer.`, 'Remove', true))) return;
    await native.secretSet(keyVariable(p.name), '').catch(() => {});
    const out = await store.cli(['providers', 'remove', p.name]);
    if (out.code !== 0) return store.toast(failure(out), 'error');
    store.toast(`Removed ${p.title}`, 'ok');
    const stays = (route: string) => providerOf(route) !== p.name;
    const { favoriteModels, recentModels, defaultModel, lastModel } = s.settings;
    s.update({ favoriteModels: favoriteModels.filter(stays), recentModels: recentModels.filter(stays), defaultModel: stays(defaultModel) ? defaultModel : '', lastModel: stays(lastModel) ? lastModel : '' });
    void store.renewEngines();
    void store.loadCatalog();
  };
  return (
    <Page title="Providers" lead="Where models come from. Keys are kept in this computer's credential store, never in a file. The ramharness terminal and VS Code extension use the same ones.">
      <ChatGpt />
      <Section title="Ready to use" lead="Paste a key and its models are there. With more than one key for a provider, the next one takes over when a key reaches its limit. raminfer and Ollama need no key.">
        {builtIn.map((k) => <KeyRow key={k.name} k={k} stored={!!stored[k.name]} inEnv={!!env[k.name]} onChange={load} />)}
      </Section>
      <Section title="Your own" lead="Any server that speaks the OpenAI Chat Completions API, in the cloud or on this computer." action={form === null && <button className="btn sm" onClick={() => setForm('')}><Icon.Plus size={13} /> Add a provider</button>}>
        {form === '' && <ServerForm onDone={() => setForm(null)} />}
        {servers.map((p) => form === p.name ? <ServerForm key={p.name} of={p} onDone={() => setForm(null)} /> : (
          <Row key={p.name} title={<span>{p.title} {p.error ? <span className="tag warn">Not answering</span> : <span className="tag ok">{p.models.length} models</span>}</span>} desc={<><code>{p.base_url}</code>{p.error && ` It ${why(p.error)}.`}</>}>
            <Keys name={keyVariable(p.name)} provider={p.title!} onChange={load} />
            <button className="btn sm" onClick={() => setForm(p.name)}>Change</button>
            <button className="btn sm danger" onClick={() => void remove(p)}>Remove</button>
          </Row>
        ))}
        {!servers.length && form === null && <Row title="None yet" desc="Groq, DeepSeek, Mistral, LM Studio, your company's gateway and others." />}
      </Section>
      <Section title="Web search" lead="Works without a key, through Exa and then DuckDuckGo. The services you add here are asked when those fail or find nothing.">
        {SEARCH.map((k) => <KeyRow key={k.name} k={k} stored={!!stored[k.name]} inEnv={!!env[k.name]} onChange={load} />)}
      </Section>
      <button className="btn sm ghost" onClick={() => setAdvanced(!advanced)}>
        <Icon.ChevronDown size={13} style={{ transform: advanced ? 'none' : 'rotate(-90deg)' }} /> Other addresses for the built-in ones
      </button>
      {advanced && <Section>
        {[...builtIn, { provider: 'Ollama', base: 'RAMHARNESS_OLLAMA_BASE_URL' }, { provider: 'raminfer', base: 'RAMHARNESS_RAMINFER_BASE_URL' }].map((k) => (
          <Row key={k.base} title={k.provider}>
            <input className="input" aria-label={`Address of ${k.provider}`} placeholder="default" defaultValue={s.settings.env[k.base!] ?? ''} onBlur={(e) => s.update({ env: { ...s.settings.env, [k.base!]: e.target.value.trim() } })} />
          </Row>
        ))}
      </Section>}
    </Page>
  );
}
