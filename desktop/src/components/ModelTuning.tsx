// The settings a model takes, drawn from what the engine says about its provider.

import { useEffect, useState } from 'react';
import { EFFORTS, type ModelSettings, type SettingSpec, providerName, providerOf, typed } from '../lib/models';
import { useStore } from '../lib/store';
import * as Icon from './icons';

type Change = (patch: ModelSettings) => void;

const SEEDS = 1_000_000;

function Choice({ spec, value, disabled, set }: { spec: SettingSpec; value: unknown; disabled?: boolean; set: (v: unknown) => void }) {
  const now = String(value ?? '');
  return (
    <div className="seg effort" role="radiogroup" aria-label={spec.label}>
      {['', ...(spec.choices ?? [])].map((c) => {
        const known = spec.name === 'effort' || !c ? EFFORTS[c] : undefined;
        return (
          <button key={c} role="radio" aria-checked={now === c} disabled={disabled} title={known?.desc} className={now === c ? 'on' : ''} onClick={() => set(c || null)}>
            {known?.label ?? c.charAt(0).toUpperCase() + c.slice(1)}
          </button>
        );
      })}
    </div>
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
        onPointerUp={done}
        onKeyUp={done}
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
        placeholder={whole ? 'Auto' : 'None. Separate them with commas'}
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
  const said = spec.name === 'effort' ? EFFORTS[String(value ?? '')]?.desc : spec.help;
  return (
    <div className="tune">
      <div className="tune-row">
        <span className="tune-label">{spec.label}</span>
        <span className={`d ${ignored ? 'refused' : ''}`}>{off ?? (ignored ? 'This model does not take it' : said)}</span>
      </div>
      {spec.kind === 'choice' ? <Choice spec={spec} value={value} disabled={!!off} set={set} />
        : spec.kind === 'switch' ? <Choice spec={{ ...spec, choices: ['on', 'off'] }} value={value === undefined ? '' : value ? 'on' : 'off'} set={(v) => set(v === null ? null : v === 'on')} />
        : spec.kind === 'number' ? <Slider spec={spec} value={value} set={set} />
        : <Field spec={spec} value={value} set={set} />}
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
    <div className="tune">
      <div className="tune-row">
        <span className="tune-label">Anything else</span>
        <span className="d">Sent to the provider as you type it</span>
      </div>
      {extra.map(([key, v]) => (
        <div key={key} className="tune-own">
          <code>{key}</code>
          <code>{JSON.stringify(v)}</code>
          {ignored.includes(key) && <span className="d refused">not taken</span>}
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

/** `brief` shows only the effort, for the bottom of the model list. */
export function ModelTuning({ route, settings, ignored = [], brief, onChange }: { route: string; settings: ModelSettings; ignored?: string[]; brief?: boolean; onChange: Change }) {
  const s = useStore();
  const specs = s.settingsFor(route);
  const thinks = s.modelInfo(route)?.reasoning !== false && providerOf(route) !== 'echo';
  const shown = brief ? specs.filter((x) => x.name === 'effort') : specs;
  return (
    <div className="tuning">
      {shown.map((spec) => (
        <SettingRow
          key={spec.name}
          spec={spec}
          value={settings[spec.name]}
          ignored={ignored.includes(spec.name)}
          off={spec.name === 'effort' && !thinks ? 'This model does not think first' : undefined}
          onChange={onChange}
        />
      ))}
      {!brief && <OwnSettings known={specs} settings={settings} ignored={ignored} onChange={onChange} />}
      {!brief && Object.keys(settings).length > 0 && (
        <button className="picker-more" onClick={() => onChange(Object.fromEntries(Object.keys(settings).map((k) => [k, null])))}>
          Set everything back to {providerName(route)}'s defaults
        </button>
      )}
    </div>
  );
}
