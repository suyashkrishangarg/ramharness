import { useState } from 'react';
import { type Cadence, DAYS, type Schedule, describe, nextRun } from '../lib/schedules';
import type { PermissionMode } from '../lib/settings';
import { modelName } from '../lib/models';
import { useStore } from '../lib/store';
import { MODES } from './Composer';
import { ModelPicker } from './ModelPicker';
import { Switch, confirmAction } from './common';
import * as Icon from './icons';

const IDEAS: Pick<Schedule, 'name' | 'prompt' | 'cadence' | 'time' | 'day'>[] = [
  { name: 'Morning summary', prompt: 'Read the commits since yesterday morning and sum up what changed, what looks unfinished and what I should do first today.', cadence: 'weekdays', time: '09:00', day: 1 },
  { name: 'Weekly tidy', prompt: 'Look through this project for dead code, stale TODOs and outdated docs. List what you find with file names; change nothing.', cadence: 'weekly', time: '16:00', day: 5 },
  { name: 'Nightly tests', prompt: 'Run the whole test suite. If something fails, find the cause and tell me what to fix.', cadence: 'daily', time: '21:00', day: 1 },
];

function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

function Editor({ start, onDone }: { start: Schedule; onDone: () => void }) {
  const s = useStore();
  const [v, setV] = useState(start);
  const [models, setModels] = useState(false);
  const set = (patch: Partial<Schedule>) => setV({ ...v, ...patch });
  const ready = v.name.trim() && v.prompt.trim() && v.project;
  return (
    <form
      className="card schedule-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (!ready) return;
        s.saveSchedule({ ...v, name: v.name.trim(), prompt: v.prompt.trim(), nextAt: nextRun(v, Date.now()) });
        onDone();
      }}
    >
      <label>
        <span>Name</span>
        <input className="input" autoFocus value={v.name} placeholder="Morning summary" onChange={(e) => set({ name: e.target.value })} />
      </label>
      <label>
        <span>What to do</span>
        <textarea className="textarea prose-area" rows={4} value={v.prompt} placeholder="Write it as you would in a chat." onChange={(e) => set({ prompt: e.target.value })} />
      </label>
      <div className="form-line">
        <label>
          <span>How often</span>
          <select className="select" value={v.cadence} onChange={(e) => set({ cadence: e.target.value as Cadence })}>
            <option value="hourly">Every hour</option>
            <option value="daily">Every day</option>
            <option value="weekdays">Weekdays</option>
            <option value="weekly">Every week</option>
            <option value="manual">Only when I run it</option>
          </select>
        </label>
        {v.cadence === 'weekly' && (
          <label>
            <span>Day</span>
            <select className="select" value={v.day} onChange={(e) => set({ day: Number(e.target.value) })}>
              {DAYS.map((d, i) => <option key={d} value={i}>{d}</option>)}
            </select>
          </label>
        )}
        {v.cadence !== 'manual' && (
          <label>
            <span>{v.cadence === 'hourly' ? 'Minute' : 'Time'}</span>
            <input className="input" type="time" required value={v.time} onChange={(e) => e.target.value && set({ time: e.target.value })} />
          </label>
        )}
      </div>
      <div className="form-line">
        <label>
          <span>Project</span>
          <select className="select" value={v.project} onChange={(e) => set({ project: e.target.value })}>
            {s.projects.map((p) => <option key={p.path} value={p.path}>{p.name}</option>)}
          </select>
        </label>
        <label>
          <span>It may</span>
          <select className="select" value={v.mode} onChange={(e) => set({ mode: e.target.value as PermissionMode })}>
            {MODES.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
          </select>
        </label>
        <div className="field">
          <span>Model</span>
          <span style={{ position: 'relative' }}>
            <button type="button" className="btn" onClick={() => setModels(!models)}>
              {v.model ? modelName(v.model) : 'Default'} <Icon.ChevronDown size={13} />
            </button>
            {models && <ModelPicker current={v.model || s.defaultRoute} onPick={(model) => set({ model })} onClose={() => setModels(false)} />}
          </span>
        </div>
      </div>
      <div className="save-bar">
        <button type="button" className="btn ghost" onClick={onDone}>Cancel</button>
        <button className="btn primary" disabled={!ready}>Save</button>
      </div>
    </form>
  );
}

export function Scheduled() {
  const s = useStore();
  const [editing, setEditing] = useState<Schedule | null>(null);
  const blank = (from: Partial<Schedule> = {}): Schedule => ({
    id: crypto.randomUUID(), name: '', prompt: '', project: s.activeProject ?? s.projects[0]?.path ?? '', model: '',
    mode: 'read-only', cadence: 'weekdays', time: '09:00', day: 1, enabled: true, runs: [], ...from,
  });
  return (
    <div className="page-view">
      <div className="page-inner page">
        <div className="page-title">
          <h3>Scheduled</h3>
          {!editing && s.projects.length > 0 && (
            <button className="btn primary" onClick={() => setEditing(blank())}><Icon.Plus size={15} /> New task</button>
          )}
        </div>
        <p className="lead">Work the agent starts on its own, each time in a new chat. Tasks run while ramharness is open; one you missed runs when you open it again.</p>
        {editing && <Editor key={editing.id} start={editing} onDone={() => setEditing(null)} />}
        {!s.projects.length && <div className="blank"><Icon.Clock size={26} /><b>Open a project first</b><span>A task works inside a project folder.</span></div>}
        <div className="schedule-list">
          {s.schedules.filter((t) => t.id !== editing?.id).map((t) => {
            const last = t.runs[0];
            return (
              <div key={t.id} className="card schedule">
                <div className="lbl">
                  <b>{t.name}</b>
                  <span className="d">
                    {describe(t)} · {s.projects.find((p) => p.path === t.project)?.name ?? 'project removed'}
                    {t.enabled && t.nextAt ? ` · next ${when(t.nextAt)}` : ''}
                  </span>
                  {last && (
                    <button className="link" onClick={() => void s.openSession(last.sessionId)}>Last run {when(last.at)}</button>
                  )}
                </div>
                <button className="btn sm" onClick={() => void s.runSchedule(t)}>Run now</button>
                <button className="icon-btn sm" title="Edit" onClick={() => setEditing(t)}><Icon.Pencil size={14} /></button>
                <button
                  className="icon-btn sm"
                  title="Delete"
                  onClick={() => void confirmAction(`Delete the task "${t.name}"? Its past chats stay.`, 'Delete', true).then((ok) => ok && s.removeSchedule(t.id))}
                >
                  <Icon.Trash size={14} />
                </button>
                {t.cadence !== 'manual' && <Switch on={t.enabled} label={`Run ${t.name}`} onChange={(enabled) => s.saveSchedule({ ...t, enabled, nextAt: nextRun(t, Date.now()) })} />}
              </div>
            );
          })}
        </div>
        {!editing && !s.schedules.length && s.projects.length > 0 && (
          <div className="starters">
            {IDEAS.map((idea) => (
              <button key={idea.name} className="starter" onClick={() => setEditing(blank(idea))}>
                <b>{idea.name}</b>
                {describe({ ...blank(), ...idea })}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
