// The settings a model takes, drawn from what the engine says about its provider.

import { useEffect, useRef, useState } from 'react';
import { EFFORTS, type ModelSettings, type SettingSpec, modelName, providerName, typed } from '../lib/models';
import { useStore } from '../lib/store';
import * as Icon from './icons';

type Change = (patch: ModelSettings) => void;

const SEEDS = 1_000_000;

/** Settings people reach for; the others wait behind "More". */
const COMMON = ['effort', 'temperature', 'max_tokens', 'thinking_budget'];

function Choice({ spec, value, disabled, set }: { spec: SettingSpec; value: unknown; disabled?: boolean; set: (v: unknown) => void }) {
  return (
    <select className="select" aria-label={spec.label} value={String(value ?? '')} disabled={disabled} onChange={(e) => set(e.target.value || null)}>
      {['', ...(spec.choices ?? [])].map((c) => (
        <option key={c} value={c}>{(spec.name === 'effort' || !c ? EFFORTS[c]?.label : undefined) ?? c.charAt(0).toUpperCase() + c.slice(1)}</option>
      ))}
    </select>
  );
}

/** A slider with its value beside it; the value is a button back to auto. */
function Slider({ spec, value, set }: { spec: SettingSpec; value: unknown; set: (v: unknown) => void }) {
  const given = typeof value === 'number' ? value : null;
  const [at, setAt] = useState(given);
  useEffect(() => setAt(given), [given]);
  const { min = 0, max = 1, step = 0.1 } = spec;
  // Where most models start: no penalty, or the middle.
  const rest = min < 0 ? 0 : spec.name === 'top_p' ? 1 : spec.name === 'min_p' ? 0 : 1;
  const done = () => at !== null && at !== given && set(at);
  return (
    <div className="temp">
      <input
        type="range"
        min={min}
        max={max}
        step={step}
        value={at ?? rest}
        className={at === null ? 'auto' : ''}
        aria-label={spec.label}
        aria-valuetext={at === null ? 'Auto' : String(at)}
        onChange={(e) => setAt(Number(e.target.value))}
        // A press where the handle rests changes nothing on screen, yet it picks that value.
        onPointerUp={(e) => { const v = Number(e.currentTarget.value); setAt(v); if (v !== given) set(v); }}
        onKeyUp={done}
        onBlur={done}
      />
      <button className={`temp-value ${at === null ? '' : 'set'}`} title={at === null ? 'Set by the model' : 'Back to auto'} onClick={() => set(null)}>
        {at === null ? 'Auto' : at}
        {at !== null && <Icon.X size={11} />}
      </button>
    </div>
  );
}

/** A number or text, taken when the user leaves the field or presses Enter. */
function Field({ spec, value, set }: { spec: SettingSpec; value: unknown; set: (v: unknown) => void }) {
  const shown = Array.isArray(value) ? value.join(', ') : value === undefined ? '' : String(value);
  const [text, setText] = useState(shown);
  useEffect(() => setText(shown), [shown]);
  const whole = spec.kind === 'whole';
  const take = () => {
    if (text === shown) return;
    if (whole) set(text === '' ? null : Math.min(Math.max(Number(text), spec.min ?? 0), spec.max ?? Number.MAX_SAFE_INTEGER));
    else set(text.trim() ? text.split(',').map((t) => t.trim()).filter(Boolean).slice(0, 4) : null);
  };
  return (
    <div className="tune-field">
      <input
        className="input"
        inputMode={whole ? 'numeric' : undefined}
        placeholder={whole ? 'Auto' : 'None'}
        aria-label={spec.label}
        value={text}
        onChange={(e) => setText(whole ? e.target.value.replace(/\D/g, '') : e.target.value)}
        onBlur={take}
        onKeyDown={(e) => e.key === 'Enter' && (e.preventDefault(), take())}
      />
      {spec.name === 'seed' && <button className="btn sm" onClick={() => set(Math.floor(Math.random() * SEEDS))}>Pick one</button>}
    </div>
  );
}

function SettingRow({ spec, value, ignored, off, onChange }: { spec: SettingSpec; value: unknown; ignored: boolean; off?: string; onChange: Change }) {
  const set = (v: unknown) => onChange({ [spec.name]: v });
  const said = off ?? (ignored ? 'This model does not take it' : `${spec.help}${spec.kind === 'texts' ? '. Separate them with commas' : ''}`);
  return (
    <div className="row tune">
      <div className="lbl">
        <b>{spec.label}</b>
        <span className={ignored ? 'refused' : ''}>{said}</span>
      </div>
      <div className="ctl">
        {spec.kind === 'choice' ? <Choice spec={spec} value={value} disabled={!!off} set={set} />
          : spec.kind === 'switch' ? <Choice spec={{ ...spec, choices: ['on', 'off'] }} value={value === undefined ? '' : value ? 'on' : 'off'} set={(v) => set(v === null ? null : v === 'on')} />
          : spec.kind === 'number' ? <Slider spec={spec} value={value} set={set} />
          : <Field spec={spec} value={value} set={set} />}
      </div>
    </div>
  );
}

/** For a setting too new for the engine's list. It is sent as it was typed. */
function OwnSettings({ known, settings, ignored, onChange }: { known: SettingSpec[]; settings: ModelSettings; ignored: string[]; onChange: Change }) {
  const [name, setName] = useState('');
  const [value, setValue] = useState('');
  const extra = Object.entries(settings).filter(([key]) => !known.some((s) => s.name === key));
  const add = () => {
    if (!name.trim() || !value.trim()) return;
    onChange({ [name.trim()]: typed(value.trim()) });
    setName('');
    setValue('');
  };
  return (
    <div className="row stack tune">
      <div className="lbl">
        <b>Anything else</b>
        <span>A setting that is not listed, by the provider's own name. It is sent as you type it.</span>
      </div>
      {extra.map(([key, v]) => (
        <div key={key} className="tune-own">
          <code>{key}</code>
          <code>{JSON.stringify(v)}</code>
          {ignored.includes(key) && <span className="refused">not taken</span>}
          <button className="icon-btn sm" title={`Remove ${key}`} onClick={() => onChange({ [key]: null })}><Icon.X size={12} /></button>
        </div>
      ))}
      <form className="tune-field" onSubmit={(e) => { e.preventDefault(); add(); }}>
        <input className="input" placeholder="name" aria-label="Setting name" value={name} onChange={(e) => setName(e.target.value)} />
        <input className="input" placeholder="value" aria-label="Setting value" value={value} onChange={(e) => setValue(e.target.value)} />
        <button className="btn sm" disabled={!name.trim() || !value.trim()}>Add</button>
      </form>
    </div>
  );
}

export function ModelTuning({ route, settings, ignored = [], onChange }: { route: string; settings: ModelSettings; ignored?: string[]; onChange: Change }) {
  const s = useStore();
  const specs = s.settingsFor(route);
  const thinks = s.modelInfo(route)?.reasoning !== false;
  const rare = specs.filter((x) => !COMMON.includes(x.name));
  const set = Object.keys(settings);
  const known = (k: string) => COMMON.includes(k) && specs.some((x) => x.name === k);
  const row = (spec: SettingSpec) => (
    <SettingRow
      key={spec.name}
      spec={spec}
      value={settings[spec.name]}
      ignored={ignored.includes(spec.name)}
      off={spec.name === 'effort' && !thinks ? 'This model does not think first' : undefined}
      onChange={onChange}
    />
  );
  const changed = set.filter((k) => !known(k)).length;
  return (
    <div className="tuning">
      {specs.filter((x) => COMMON.includes(x.name)).map(row)}
      <details className="more" open={changed > 0 || undefined}>
        <summary><Icon.Chevron size={14} className="chev" /> More settings {changed > 0 && <span className="d">{changed} changed</span>}</summary>
        {rare.map(row)}
        <OwnSettings known={specs} settings={settings} ignored={ignored} onChange={onChange} />
      </details>
      {set.length > 0 && (
        <button className="btn sm" onClick={() => onChange(Object.fromEntries(set.map((k) => [k, null])))}>
          Back to {providerName(route)}'s defaults
        </button>
      )}
    </div>
  );
}

/** The same, in a window over a chat. */
export function TuningWindow({ onClose, ...p }: Parameters<typeof ModelTuning>[0] & { onClose: () => void }) {
  const box = useRef<HTMLDialogElement>(null);
  useEffect(() => box.current?.showModal(), []);
  return (
    <dialog
      ref={box}
      className="modal tune-window"
      aria-label={`Settings for ${modelName(p.route)}`}
      onCancel={(e) => { e.preventDefault(); onClose(); }}
      onMouseDown={(e) => { e.stopPropagation(); if (e.target === box.current) onClose(); }}
    >
      <header>
        <div>
          <h4>{modelName(p.route)}</h4>
          <span className="d">Settings for this model. Auto leaves it to {providerName(p.route)}.</span>
        </div>
        <button className="icon-btn" title="Close (Esc)" onClick={onClose}><Icon.X size={17} /></button>
      </header>
      <div className="tune-in"><ModelTuning {...p} /></div>
    </dialog>
  );
}
