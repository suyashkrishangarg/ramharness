import { describe, expect, it } from 'vitest';
import { Transcript, blockedByTrust, blockedOffline, lineDiff, summarize, type EngineEvent } from './transcript';
import { splitParts } from './genui';

let seq = 0;
const ev = (kind: string, payload: Record<string, unknown>, s = seq++): EngineEvent => ({ seq: s, kind, payload });

describe('Transcript', () => {
  it('says what a search looked for and which lines were read', () => {
    const short = (path: string) => path.replace('C:/p/', '');
    expect(summarize('grep', { pattern: 'a|b', path: '.' })).toBe('“a|b”');
    expect(summarize('grep', { pattern: 'a', path: 'C:/p/src', include: '*.ts' }, short)).toBe('“a” in src, *.ts');
    expect(summarize('read', { path: 'C:/p/a.ts', offset: 10, limit: 5 }, short)).toBe('a.ts, lines 10 to 14');
    expect(summarize('read', { path: 'a.ts' })).toBe('a.ts');
  });

  it('adds up what a turn read from the cache', () => {
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't', prompt: 'x' }));
    for (const cached of [0, 40]) t.apply(ev('model.call', { turn_id: 't', text: 'ok', cached_input_tokens: cached, usage: { input_tokens: 50 } }));
    t.apply(ev('turn.completed', { turn_id: 't', usage: { input_tokens: 100, output_tokens: 2 } }));
    expect(t.items.at(-1)).toMatchObject({ kind: 'turnEnd', usage: { input_tokens: 100, cached_input_tokens: 40 } });
  });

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

  it('shows a command as it was typed, not the text it stands for', () => {
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't1', prompt: 'Review the changes. First…', typed: '/review' }));
    expect(t.items[0]).toMatchObject({ kind: 'user', text: '/review' });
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

  it('keeps what the user says while it works as their own message', () => {
    seq = 0;
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't', prompt: 'hi' }));
    t.pendingSteer('what is the date?');
    t.pendingSteer('two\nlines');
    const note = '[the user, while you worked] what is the date?\n[the user, while you worked] two\nlines';
    t.apply(ev('context.note', { turn_id: 't', source: 'steer', message: note }));
    t.apply(ev('turn.completed', { turn_id: 't', message: 'Tuesday' }));
    const said = t.items.filter((i) => i.kind === 'user');
    expect(said.map((i) => [i.text, !!i.pending, !!i.steer])).toEqual([
      ['hi', false, false],
      ['what is the date?', false, true],
      ['two\nlines', false, true],
    ]);
  });

  it('keeps a message the agent never read when the turn is stopped', () => {
    seq = 0;
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't', prompt: 'hi' }));
    t.pendingSteer('and this');
    t.apply(ev('turn.cancelled', { turn_id: 't' }));
    const last = t.items.filter((i) => i.kind === 'user').pop();
    expect(last).toMatchObject({ text: 'and this', pending: false, unread: true });
  });

  it('gathers what the model thought and times it', () => {
    seq = 0;
    const t = new Transcript();
    const at = (e: EngineEvent, ms: number): EngineEvent => ({ ...e, recorded_at_ms: ms });
    t.apply(at(ev('turn.started', { turn_id: 't', prompt: 'x' }), 1000));
    t.apply(at(ev('reasoning.delta', { turn_id: 't', item_id: 'm', delta: 'First ' }), 2000));
    t.apply(at(ev('reasoning.delta', { turn_id: 't', item_id: 'm', delta: 'then.' }), 5000));
    t.apply(at(ev('model.call', { turn_id: 't', text: 'ok', settings: { ignored: ['temperature'] } }), 6000));
    const thought = t.items.find((i) => i.kind === 'thinking');
    expect(thought).toMatchObject({ text: 'First then.', streaming: false, startedAt: 1000, endedAt: 5000 });
    expect(t.ignored).toEqual(['temperature']);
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

  it('takes what a denied call asked for from the model step', () => {
    const t = new Transcript();
    t.apply(ev('model.call', { turn_id: 't', tool_calls: [{ id: 'd', name: 'pwsh', arguments: '{"command":"python --version"}' }] }, 0));
    t.apply(ev('tool.denied', { turn_id: 't', call_id: 'd', tool: 'pwsh', reason: 'policy' }, 1));
    expect(t.items.at(-1)).toMatchObject({ kind: 'tool', status: 'denied', summary: 'python --version' });
  });

  it('does not count the time it waited for the user as work', () => {
    const t = new Transcript();
    const at = (kind: string, payload: Record<string, unknown>, recorded_at_ms: number) => t.apply({ seq: ++seq, kind, payload: { turn_id: 'w', ...payload }, recorded_at_ms });
    at('turn.started', { prompt: 'x' }, 1000);
    at('model.call', {}, 3000);
    at('policy.decision', { decision: 'approved' }, 63_000);
    at('tool.started', { call_id: 'a', tool: 'pwsh' }, 63_000);
    at('tool.completed', { call_id: 'a', tool: 'pwsh' }, 68_000);
    at('model.call', {}, 69_000);
    at('tool.started', { call_id: 'b', tool: 'ask_user' }, 69_010);
    at('tool.completed', { call_id: 'b', tool: 'ask_user' }, 99_010);
    at('turn.completed', {}, 100_000);
    expect(t.items.at(-1)).toMatchObject({ kind: 'turnEnd', durationMs: 9000 });
  });

  it('knows when the newest turn was blocked for want of trust', () => {
    const t = new Transcript();
    t.apply(ev('turn.started', { turn_id: 't', prompt: 'run the tests' }, 0));
    t.apply(ev('tool.denied', { turn_id: 't', call_id: 'd', tool: 'pwsh', reason: 'the project is unknown; executable and extension calls need an explicit trust decision' }, 1));
    expect(blockedByTrust(t.items)).toBe(t.items.at(-1)!.id);
    t.apply(ev('turn.started', { turn_id: 'u', prompt: 'never mind' }, 2));
    t.apply(ev('tool.denied', { turn_id: 'u', call_id: 'e', tool: 'pwsh', reason: 'policy' }, 3));
    expect(blockedByTrust(t.items)).toBeNull();
  });

  it('finds a command the sandbox kept offline, in the newest turn only', () => {
    const t = new Transcript();
    const note = '[ramharness] The sandbox of this session keeps commands off the internet; the computer itself may be online.';
    t.apply(ev('turn.started', { turn_id: 't', prompt: 'install it' }, 0));
    t.apply(ev('tool.failed', { turn_id: 't', call_id: 'd', tool: 'pwsh', output: `${'x\n'.repeat(200_000)}${note}` }, 1));
    t.apply(ev('tool.completed', { turn_id: 't', call_id: 'e', tool: 'pwsh', output: 'fine' }, 2));
    expect(blockedOffline(t.items)).toBe(t.items.at(-2)!.id);
    t.apply(ev('turn.started', { turn_id: 'u', prompt: 'never mind' }, 3));
    expect(blockedOffline(t.items)).toBeNull();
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

describe('activity', () => {
  it('says which file is being written and ends the thought', () => {
    const t = new Transcript();
    t.apply({ seq: 1, kind: 'turn.started', payload: { prompt: 'x', turn_id: 'a' }, recorded_at_ms: 1000 });
    t.apply({ seq: 2, kind: 'reasoning.delta', payload: { turn_id: 'a', delta: 'Hm.' }, recorded_at_ms: 2000 });
    t.apply({ seq: 3, kind: 'tool.input', payload: { turn_id: 'a', tool: 'write', target: 'a.html', bytes: 5000 }, recorded_at_ms: 9000 });
    expect(t.activity).toBe('Writing a.html (5 KB)');
    expect(t.items[1]).toMatchObject({ kind: 'thinking', streaming: false, endedAt: 2000 });
    t.apply({ seq: 4, kind: 'model.call', payload: { turn_id: 'a' }, recorded_at_ms: 9500 });
    expect(t.activity).toBe('');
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
  it('says when the earlier part was summarized, not when old outputs were cleared', () => {
    const t = new Transcript();
    t.apply({ seq: 0, kind: 'context.reduced', payload: { reduction: 'tool_outputs_cleared' } });
    expect(t.items).toEqual([]);
    t.apply({ seq: 1, kind: 'context.reduced', payload: { reduction: 'summary' } });
    expect(t.items[0]).toMatchObject({ kind: 'status', tone: 'info' });
  });

  it('hides the harness talking to the model but keeps teammates', () => {
    const t = new Transcript();
    t.apply({ seq: 0, kind: 'context.note', payload: { source: 'mode', message: 'mode: plan off' } });
    t.apply({ seq: 1, kind: 'context.note', payload: { source: 'team', message: 'reviewer: done' } });
    expect(t.items.map((i) => (i as { text?: string }).text)).toEqual(['reviewer: done']);
  });

  it('shows what a goal still misses, not the words to the model', () => {
    const t = new Transcript();
    t.apply({ seq: 0, kind: 'context.note', payload: { source: 'goal', message: '[goal] You work on this until it is done.' } });
    t.apply({ seq: 1, kind: 'context.note', payload: { source: 'goal', message: '[goal] Not done yet. `npm test` ended with exit=1.\n2 failed\n\nGo on until it is: put the work right, not the check.' } });
    expect(t.items).toMatchObject([{ kind: 'note', source: 'goal', text: 'Not done yet. `npm test` ended with exit=1.\n2 failed' }]);
  });

  it('does not repeat a reply that was put together from its parts', () => {
    const t = new Transcript();
    t.apply({ seq: 0, kind: 'turn.started', payload: { turn_id: 't', prompt: 'x' } });
    for (const [i, text] of ['The server is up.', 'Let me look.', 'It still runs.'].entries()) {
      t.apply({ seq: i + 1, kind: 'item.completed', payload: { turn_id: 't', item_id: `m${i}`, text } });
    }
    t.apply({ seq: 9, kind: 'turn.completed', payload: { turn_id: 't', message: 'The server is up.\n\nIt still runs.' } });
    expect(t.items.filter((i) => i.kind === 'assistant')).toHaveLength(3);
  });

  it('shows who wrote, once per teammate', () => {
    const t = new Transcript();
    t.apply({ seq: 0, kind: 'context.note', payload: { source: 'team', message: '[message from ann] [idle; its final reply] Done.\n\nAll green.\n\n[message from bob] half way' } });
    expect(t.items).toMatchObject([{ kind: 'note', source: 'ann', text: 'Done.\n\nAll green.' }, { kind: 'note', source: 'bob', text: 'half way' }]);
  });
});

describe('a message that could not be sent', () => {
  it('stays, and goes with its error when it is sent again', () => {
    const t = new Transcript();
    t.pushUnsent('hello', []);
    t.pushStatus('The engine could not start.');
    expect(t.items[0]).toMatchObject({ kind: 'user', text: 'hello', unsent: true });
    t.dropUnsent(t.items[0].id);
    expect(t.items).toEqual([]);
  });
});
