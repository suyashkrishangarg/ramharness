// The start page while nothing can answer yet: the ways to a model, in one place.

import { useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { PROVIDER_KEYS, useStore } from '../lib/store';
import { PLAN_HINT, SignIn } from '../settings/ChatGpt';
import { KEYS, saveKey } from '../settings/Providers';
import { Row } from './common';

export function Setup() {
  const s = useStore();
  const [name, setName] = useState(KEYS[0].name);
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState('');
  const { provider, url, what } = KEYS.find((k) => k.name === name)!;
  const save = async () => {
    if (!key.trim() || busy) return;
    setBusy(true);
    setSaid('');
    try {
      await saveKey(name, provider, key);
      // With a model to choose, this card is gone by now.
      const answer = s.catalog.find((p) => PROVIDER_KEYS[p.name] === name);
      setSaid(`The key is saved, but ${provider} gave no models${answer?.error ? `: ${answer.error}` : '.'}`);
      setKey('');
    } catch (e) {
      setSaid(String((e as Error).message ?? e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="setup" aria-label="Connect a model to start">
      <h2>Connect a model to start</h2>
      <SignIn title="Your ChatGPT plan" desc={PLAN_HINT} />
      <Row title="A key from a provider" desc={<>{what} <a href="#" onClick={(e) => { e.preventDefault(); void openUrl(url!); }}>Get a key</a></>}>
        <form className="keys" onSubmit={(e) => { e.preventDefault(); void save(); }}>
          <select className="select" aria-label="Provider" value={name} onChange={(e) => setName(e.target.value)}>
            {KEYS.map((k) => <option key={k.name} value={k.name}>{k.provider}</option>)}
          </select>
          <input className="input" type="password" autoComplete="off" aria-label={`${provider} key`} placeholder="Paste key" value={key} onChange={(e) => setKey(e.target.value)} />
          <button className={`btn sm ${key.trim() ? 'primary' : ''}`} disabled={!key.trim() || busy}>{busy ? 'Checking…' : 'Save'}</button>
        </form>
      </Row>
      {said && <p className="server-said" role="alert">{said}</p>}
      <Row title="A model on this computer" desc="Start Ollama or raminfer, then look again.">
        <button className="btn sm" disabled={s.catalogLoading} onClick={() => void s.loadCatalog()}>{s.catalogLoading ? 'Looking…' : 'Look again'}</button>
      </Row>
      <Row title="Any other server" desc="Groq, DeepSeek, Mistral, LM Studio, your company's gateway and others.">
        <button className="btn sm" onClick={() => s.openSettings('keys')}>Add a provider</button>
      </Row>
    </section>
  );
}
