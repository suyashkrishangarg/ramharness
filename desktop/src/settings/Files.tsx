// Edit a settings file in place.
import { useEffect, useState, type ReactNode } from 'react';
import { openPath } from '@tauri-apps/plugin-opener';
import { native } from '../lib/bridge';
import { store } from '../lib/store';
import { Row } from '../components/common';
import { Section } from './parts';

export function JsonFile({ path, title, desc, template }: { path: string; title: string; desc: ReactNode; template: string }) {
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
      void store.renewEngines();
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

export function TextFile({ path, title, desc }: { path: string; title: string; desc: string }) {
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
        <textarea className="textarea" rows={9} value={text} onChange={(e) => setText(e.target.value)} placeholder="Nothing written yet. For example: how to build and test, and what to leave alone." />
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
