import { describe, expect, it } from 'vitest';
import { Transcript, lineDiff, type EngineEvent } from './transcript';
import { splitParts } from './genui';

let seq = 0;
const ev = (kind: string, payload: Record<string, unknown>, s = seq++): EngineEvent => ({ seq: s, kind, payload });

describe('Transcript', () => {
  it('says when a reply was cut short by the output limit', () => {
    seq = 0;
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't1', prompt: 'write' }));
    t.apply(ev('item.started', { turn_id: 't1', item_id: 'm' }));
    t.apply(ev('item.delta', { turn_id: 't1', item_id: 'm', delta: '```openui-lang\nroot = Stack([' }));
    t.apply(ev('model.call', { turn_id: 't1', text: '```openui-lang\nroot = Stack([', finish_reason: 'length' }));
    t.apply(ev('model.call', { turn_id: 't1', text: 'ok', finish_reason: 'stop' }));
    const notes = t.items.filter((i) => i.kind === 'status').map((i) => (i as { text: string }).text);
    expect(notes).toEqual(['The reply was cut short: the model reached its output limit. Ask it to continue.']);
    expect(t.items.findIndex((i) => i.kind === 'status')).toBeGreaterThan(t.items.findIndex((i) => i.kind === 'assistant'));
  });

  it('keeps replies of different turns apart although item ids repeat', () => {
    seq = 0;
    const t = new Transcript();
    for (const turn of ['t1', 't2']) {
      t.apply(ev('turn.started', { turn_id: turn, prompt: `ask ${turn}` }));
      t.apply(ev('item.started', { turn_id: turn, item_id: 'msg-1' }));
      t.apply(ev('item.delta', { turn_id: turn, item_id: 'msg-1', delta: `reply ${turn}` }));
      t.apply(ev('turn.completed', { turn_id: turn, message: `reply ${turn}` }));
    }
    const replies = t.items.filter((i) => i.kind === 'assistant').map((i) => (i as { text: string }).text);
    expect(replies).toEqual(['reply t1', 'reply t2']);
  });

  it('marks a tool done when its end arrives, and ignores a repeat', () => {
    seq = 0;
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't', prompt: 'x' }));
    t.apply(ev('tool.started', { turn_id: 't', call_id: 'c1', tool: 'glob', arguments: { pattern: '*.py' } }));
    const done = ev('tool.completed', { turn_id: 't', call_id: 'c1', tool: 'glob', output: 'a.py' });
    expect(t.apply(done)).toBe(true);
    expect(t.apply(done)).toBe(false);
    const tool = t.items.find((i) => i.kind === 'tool') as { status: string; output: string };
    expect(tool.status).toBe('done');
    expect(tool.output).toBe('a.py');
  });

  it('applies an event that arrives after a later one', () => {
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't', prompt: 'x' }, 0));
    t.apply(ev('tool.started', { turn_id: 't', call_id: 'c1', tool: 'read' }, 1));
    t.apply(ev('tool.started', { turn_id: 't', call_id: 'c2', tool: 'read' }, 3));
    t.apply(ev('tool.completed', { turn_id: 't', call_id: 'c1', tool: 'read', output: 'ok' }, 2));
    const c1 = t.items.find((i) => i.kind === 'tool' && i.callId === 'c1') as { status: string };
    expect(c1.status).toBe('done');
    expect(t.lastSeq).toBe(3);
  });

  it('shows a denied call that never started', () => {
    const t = new Transcript();
    t.apply(ev('tool.denied', { turn_id: 't', call_id: 'd', tool: 'shell', reason: 'policy' }, 0));
    const tool = t.items.find((i) => i.kind === 'tool') as { status: string };
    expect(tool.status).toBe('denied');
  });
});

describe('lineDiff', () => {
  it('finds the changed line', () => {
    const d = lineDiff(['a', 'b', 'c'], ['a', 'B', 'c']);
    expect(d.filter((l) => l.type !== 'ctx').map((l) => `${l.type}:${l.text}`)).toEqual(['del:b', 'add:B']);
  });
});

describe('splitParts', () => {
  it('splits text and generated UI, and marks an unclosed fence', () => {
    const parts = splitParts('Hi\n```openui-lang\nroot = Card([])\n```\nBye\n```openui-lang\nx = 1');
    expect(parts.map((p) => p.kind)).toEqual(['md', 'ui', 'md', 'ui']);
    expect(parts[1]).toMatchObject({ open: false });
    expect(parts[3]).toMatchObject({ open: true });
  });
});

describe('context notes', () => {
  it('hides the harness talking to the model but keeps teammates', () => {
    const t = new Transcript();
    t.apply({ seq: 0, kind: 'context.note', payload: { source: 'mode', message: 'mode: plan off' } });
    t.apply({ seq: 1, kind: 'context.note', payload: { source: 'team', message: 'reviewer: done' } });
    expect(t.items.map((i) => (i as { text?: string }).text)).toEqual(['reviewer: done']);
  });
});
