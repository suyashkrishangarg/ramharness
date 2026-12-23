// Tests for the parts of the extension that do not need VS Code. The session tests run the
// real `ramharness serve --stdio` (RAMHARNESS_EXE, default: the engine's debug build) with the
// offline echo provider. Set RAMHARNESS_LIVE=1 and GEMINI_API_KEY for the live approval test.

import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';
import { AgentSession, Approval, Question, approvalOf, serveArgs } from '../session';
import { Transcript, extractChange, summarize, verb, withoutContext } from '../transcript';

const EXE =
  process.env.RAMHARNESS_EXE ?? resolve(__dirname, '../../../../engine/target/debug/ramharness.exe');

function event(seq: number, kind: string, payload: Record<string, unknown>) {
  return { seq, kind, payload };
}

test('the transcript shows a turn: prompt, streamed reply, tools and notes', () => {
  const t = new Transcript();
  t.apply(event(1, 'turn.started', { prompt: 'fix it' }));
  t.apply(event(2, 'tool.started', { call_id: 'c1', tool: 'bash', arguments: '{"command":"cargo test"}' }));
  t.apply(event(3, 'tool.completed', { call_id: 'c1', tool: 'bash', output: 'exit=0 duration=12ms backend=mxc\nok\n[meter] step 4/60\n' }));
  t.apply(event(4, 'item.started', { item_id: 'm1', item_type: 'message' }));
  t.apply(event(5, 'item.delta', { item_id: 'm1', delta: 'Fix' }));
  t.apply(event(6, 'item.delta', { item_id: 'm1', delta: 'ed.' }));
  t.apply(event(7, 'turn.completed', { message: 'Fixed.' }));
  assert.deepEqual(
    t.items.map((it) => it.kind),
    ['user', 'tool', 'assistant'],
  );
  const tool = t.items[1];
  assert.ok(tool.kind === 'tool' && tool.status === 'done' && tool.summary === 'cargo test');
  const reply = t.items[2];
  assert.ok(reply.kind === 'assistant' && reply.text === 'Fixed.');
  // An event seen twice (a notification and a catch-up) is applied once.
  assert.equal(t.apply(event(5, 'item.delta', { item_id: 'm1', delta: 'again' })), false);
});

test('a reply that did not stream is still shown', () => {
  const t = new Transcript();
  t.apply(event(1, 'turn.started', { prompt: 'hi' }));
  t.apply(event(2, 'turn.completed', { message: 'hello' }));
  assert.deepEqual(t.items.at(-1), { kind: 'assistant', id: 'final-2', text: 'hello' });
});

test('each turn keeps its own reply, though item ids start again', () => {
  const t = new Transcript();
  for (const [i, text] of ['one', 'two', 'two'].entries()) {
    t.apply(event(i * 3 + 1, 'turn.started', { prompt: 'go', turn_id: `t${i}` }));
    if (i < 2) t.apply(event(i * 3 + 2, 'item.completed', { item_id: 'msg-1', turn_id: `t${i}`, text }));
    t.apply(event(i * 3 + 3, 'turn.completed', { message: text, turn_id: `t${i}` }));
  }
  assert.deepEqual(t.items.map((it) => ('text' in it ? it.text : '')), ['go', 'one', 'go', 'two', 'go', 'two']);
});

test('a steering message shows as sent until the agent reads it', () => {
  const t = new Transcript();
  t.apply(event(1, 'turn.started', { prompt: 'go' }));
  t.pendingSteer('use tabs');
  assert.deepEqual(t.items.at(-1), { kind: 'note', source: 'steer', text: 'use tabs', pending: true });
  t.apply(event(2, 'context.note', { source: 'steer', message: '[the user, while you worked] use tabs' }));
  const steers = t.items.filter((it) => it.kind === 'note');
  assert.deepEqual(steers, [{ kind: 'note', source: 'steer', text: 'use tabs' }]);
});

test('a call the policy denied shows, though it never started', () => {
  const t = new Transcript();
  t.apply(event(1, 'turn.started', { prompt: 'write it' }));
  t.apply(event(2, 'model.call', { tool_calls: [{ id: 'c9', arguments: '{"path":"a.txt","content":"x"}' }] }));
  assert.equal(t.apply(event(3, 'tool.denied', { call_id: 'c9', tool: 'write', output: 'denied: read-only' })), true);
  const item = t.items.at(-1);
  assert.ok(item && item.kind === 'tool' && item.status === 'denied' && item.summary === 'a.txt', JSON.stringify(item));
});

test('a turn with a checkpoint can be undone, once', () => {
  const t = new Transcript();
  t.apply(event(1, 'turn.started', { prompt: 'change it' }));
  t.apply(event(2, 'checkpoint.created', { turn_id: 't1', checkpoint_id: 7, files: 3 }));
  const turn = t.items[0];
  assert.ok(turn.kind === 'user' && turn.checkpoint === '7', JSON.stringify(turn));
  t.markUndone('7');
  assert.ok(turn.kind === 'user' && turn.undone === true);
});

test('a reply cut short by the output limit says so', () => {
  const t = new Transcript();
  t.apply(event(1, 'turn.started', { prompt: 'write' }));
  t.apply(event(2, 'model.call', { text: 'Once', finish_reason: 'length' }));
  t.apply(event(3, 'model.call', { text: 'ok', finish_reason: 'stop' }));
  const shown = t.items.filter((it) => it.kind === 'status').map((it) => (it.kind === 'status' ? it.text : ''));
  assert.deepEqual(shown, ['The reply was cut short: the model reached its output limit. Ask it to continue.']);
});

test('tool summaries name the command, path or pattern', () => {
  assert.equal(summarize('read', { path: 'src/a.rs' }), 'src/a.rs');
  assert.equal(summarize('grep', '{"pattern":"fn main"}'), 'fn main');
  assert.equal(summarize('grep', { pattern: 'main', path: 'src', include: '*.rs' }), 'main in src, *.rs');
  assert.equal(summarize('grep', { pattern: 'main', path: '.' }), 'main');
  assert.equal(summarize('todo_write', {}), 'todo_write');
});

test('a tool call reads as words, and a command as what it is for', () => {
  assert.equal(verb('pwsh', 'failed'), 'Ran');
  assert.equal(verb('grep', 'running'), 'Searching');
  assert.equal(verb('mcp__github__get_issue', 'done'), 'Used github get issue');
  assert.equal(verb('write', 'denied'), 'Not allowed to write');
  const t = new Transcript();
  t.apply(event(1, 'tool.started', { call_id: 'c1', tool: 'pwsh', arguments: { command: 'cargo test -p x', description: 'Run the tests' } }));
  const tool = t.items[0];
  assert.ok(tool.kind === 'tool' && tool.summary === 'Run the tests' && tool.command === 'cargo test -p x');
});

test('an approval is taken apart into what, why and the change', () => {
  const run = approvalOf({ approval_id: 3, tool: 'pwsh', summary: 'run `git push` (not allowed by the mode)', arguments: { command: 'git push', description: 'Push' } });
  assert.deepEqual(run, { id: 3, tool: 'pwsh', summary: 'git push', purpose: 'Push', reason: 'not allowed by the mode', shell: true, change: undefined });
  const edit = approvalOf({ approval_id: 4, tool: 'edit', summary: 'edit a.rs', arguments: { path: 'a.rs', old_string: 'x', new_string: 'y' } });
  assert.ok(!edit.shell && edit.change?.kind === 'edit' && edit.reason === '');
});

test('extractChange captures edit, write and apply_patch payloads for diff views', () => {
  assert.deepEqual(
    extractChange('edit', JSON.stringify({ path: 'a.rs', old_string: 'old', new_string: 'new', replace_all: true })),
    { kind: 'edit', path: 'a.rs', oldString: 'old', newString: 'new', replaceAll: true },
  );
  assert.deepEqual(extractChange('write', { path: 'b.txt', content: 'hello' }), {
    kind: 'write',
    path: 'b.txt',
    content: 'hello',
  });
  assert.deepEqual(extractChange('apply_patch', { patch: '*** Begin Patch\n*** End Patch' }), {
    kind: 'patch',
    patch: '*** Begin Patch\n*** End Patch',
  });
  assert.equal(extractChange('read', { path: 'a.rs' }), undefined);

  const t = new Transcript();
  t.apply(event(1, 'tool.started', { call_id: 'c1', tool: 'edit', arguments: { path: 'a.rs', old_string: 'x', new_string: 'y' } }));
  const tool = t.items[0];
  assert.ok(tool.kind === 'tool' && tool.change?.kind === 'edit' && tool.change.newString === 'y');
});

test('the serve command line carries the settings', () => {
  assert.deepEqual(
    serveArgs({ command: 'x', workspace: 'W', provider: 'gemini', permissionMode: 'read-only', trusted: true, extraArgs: ['--allow-network'] }),
    ['serve', '--stdio', '--workspace', 'W', '--any-permission-mode', '--trust-workspace', '--provider', 'gemini', '--permission-mode', 'read-only', '--allow-network'],
  );
});

/**
 * A workspace folder and, beside it (not inside it), the session root the
 * engine logs to: the agent's file tools, the snapshot and checkpoints see
 * only the workspace, as they do for a real user.
 */
function withWorkspace<T>(run: (dir: string, sessions: string) => Promise<T>): Promise<T> {
  const outer = mkdtempSync(join(tmpdir(), 'rh-vscode-'));
  const dir = join(outer, 'work');
  mkdirSync(dir);
  return run(dir, join(outer, 'sessions')).finally(async () => {
    // Windows can hold the folder for a moment after the sandbox's processes exit.
    for (let attempt = 0; attempt < 40; attempt++) {
      try {
        rmSync(outer, { recursive: true, force: true });
        return;
      } catch {
        await new Promise((done) => setTimeout(done, 250));
      }
    }
  });
}

test('a session runs prompts through the real engine', { skip: !existsSync(EXE) && `no binary at ${EXE}` }, () =>
  withWorkspace(async (dir, sessions) => {
    const session = new AgentSession({
      command: EXE,
      workspace: dir,
      provider: 'echo',
      extraArgs: ['--root', sessions],
    });
    let changes = 0;
    session.on('changed', () => changes++);
    await session.start();
    assert.ok(session.sessionId, 'a session id');
    await session.send('hello there');
    assert.equal(session.running, false);
    const kinds = session.items.map((it) => it.kind);
    assert.deepEqual(kinds, ['user', 'assistant'], JSON.stringify(session.items));
    const reply = session.items[1];
    assert.ok(reply.kind === 'assistant' && reply.text.includes('hello there'), reply.kind === 'assistant' ? reply.text : '');
    assert.ok(changes > 0, 'the view was told');
    // A second prompt in the same session.
    await session.send('again');
    assert.equal(session.items.filter((it) => it.kind === 'user').length, 2);
    const id = session.sessionId;
    await session.dispose();
    // The same chat, opened again.
    const again = new AgentSession({ command: EXE, workspace: dir, provider: 'echo', extraArgs: ['--root', sessions] });
    await again.start(id);
    assert.equal(again.sessionId, id);
    assert.deepEqual(again.items.map((it) => it.kind), ['user', 'assistant', 'user', 'assistant']);
    await again.dispose();
  }),
);

const LIVE = process.env.RAMHARNESS_LIVE === '1' && !!process.env.GEMINI_API_KEY && existsSync(EXE);

test('live: a write the mode does not allow is asked about, and a denial is shown', { skip: !LIVE && 'set RAMHARNESS_LIVE=1 and GEMINI_API_KEY' }, () =>
  withWorkspace(async (dir, sessions) => {
    const session = new AgentSession({
      command: EXE,
      workspace: dir,
      provider: 'gemini',
      permissionMode: 'read-only',
      extraArgs: ['--root', sessions],
    });
    const asked: Approval[] = [];
    session.on('approval', (approval: Approval) => {
      asked.push(approval);
      void session.resolveApproval(approval.id, false);
    });
    // The model may ask first: answer with its first option, as a user would.
    const questions: Question[] = [];
    session.on('question', (question: Question) => {
      questions.push(question);
      const answers = Object.fromEntries(
        question.questions.map((q) => [q.question, q.options[0]?.label ?? 'yes, write it']),
      );
      void session.answer(question.id, answers);
    });
    await session.start();
    await session.send('Create a file named note.txt containing the word hi. Use the write tool.');
    assert.ok(asked.length > 0, `an approval was asked (questions: ${questions.length}): ` + JSON.stringify(session.items));
    assert.ok(!existsSync(join(dir, 'note.txt')), 'the denied write did not happen');
    assert.ok(
      session.items.some((it) => it.kind === 'tool' && it.status === 'denied'),
      JSON.stringify(session.items),
    );
    await session.dispose();
  }),
);

const LIVE_PROVIDER = process.env.RAMHARNESS_LIVE_PROVIDER ?? 'gemini';

test('live: Undo changes restores the files a turn edited', { skip: !(process.env.RAMHARNESS_LIVE === '1' && existsSync(EXE)) && 'set RAMHARNESS_LIVE=1 (and RAMHARNESS_LIVE_PROVIDER, default gemini, with its key)' }, () =>
  withWorkspace(async (dir, sessions) => {
    writeFileSync(join(dir, 'greeting.txt'), 'hello\n');
    const session = new AgentSession({
      command: EXE,
      workspace: dir,
      provider: LIVE_PROVIDER,
      permissionMode: 'workspace-write',
      extraArgs: ['--root', sessions],
    });
    session.on('question', (question: Question) => {
      void session.answer(question.id, Object.fromEntries(question.questions.map((q) => [q.question, q.options[0]?.label ?? 'yes'])));
    });
    session.on('approval', (approval: Approval) => void session.resolveApproval(approval.id, true));
    try {
      await session.start();
      await session.send('Replace the word hello with goodbye in greeting.txt. Use the edit tool. Do nothing else.');
      assert.match(readFileSync(join(dir, 'greeting.txt'), 'utf8'), /goodbye/, JSON.stringify(session.items));
      const turn = session.items.find((it) => it.kind === 'user');
      assert.ok(turn && turn.kind === 'user' && turn.checkpoint, 'the turn has a checkpoint: ' + JSON.stringify(session.items));
      await session.undo(turn.checkpoint);
      assert.equal(readFileSync(join(dir, 'greeting.txt'), 'utf8'), 'hello\n');
      const after = session.items.find((it) => it.kind === 'user');
      assert.ok(after && after.kind === 'user' && after.undone);
    } finally {
      await session.dispose();
    }
  }),
);

test('what the editor added to a message is a label, not text', () => {
  assert.deepEqual(withoutContext('[Active file: src/a.ts (cursor line 3)]\n\nfix it'), { text: 'fix it', from: 'src/a.ts' });
  assert.deepEqual(withoutContext('[Active editor context: a.ts lines 1-2]\n```ts\nlet a;\n```\n\nwhy?'), { text: 'why?', from: 'a.ts lines 1-2' });
  assert.deepEqual(withoutContext('plain'), { text: 'plain' });
});
