// The chat view's page. It only shows the state the extension posts and sends back what the
// user typed; the session logic lives in the extension.
(function () {
  const vscode = acquireVsCodeApi();
  const log = document.getElementById('log');
  const status = document.getElementById('status');
  const form = document.getElementById('form');
  const input = document.getElementById('input');
  const send = document.getElementById('send');
  const stop = document.getElementById('stop');
  const fresh = document.getElementById('new');
  const contextRow = document.getElementById('context-row');
  const attach = document.getElementById('attach');
  const contextLabel = document.getElementById('context-label');
  const openTools = new Set();
  let running = false;

  function el(tag, cls, text) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  // A reply's elements, kept until its text changes: the page is drawn again on every event.
  const replies = new Map();
  function reply(item) {
    const had = replies.get(item.id);
    if (had && had.text === item.text) return had.node;
    const node = el('div', 'msg assistant');
    node.append(...rhMarkdown.elements(item.text));
    replies.set(item.id, { text: item.text, node });
    return node;
  }

  const MARKS = { running: '…', done: '✓', failed: '✗', denied: '⊘' };

  function render(items) {
    const atBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 40;
    log.replaceChildren();
    if (!items.length) {
      // A quiet empty state: the mark, one line, and how to start.
      const empty = el('div', 'empty');
      const img = el('img', 'empty-mark');
      img.src = document.body.dataset.mark || '';
      img.alt = '';
      empty.append(img, el('p', 'empty-title', 'What are we building?'), el('p', 'empty-hint', 'Ask about this workspace, or tell it what to change. It asks before it runs anything.'));
      log.append(empty);
    }
    for (const item of items) {
      if (item.kind === 'user') {
        const msg = el('div', 'msg user', item.text);
        if (item.checkpoint && !item.undone && !running) {
          // Reject a turn's edits: restore the checkpoint taken before its first change.
          const undo = el('button', 'undo-btn', 'Undo changes');
          undo.type = 'button';
          undo.title = 'Restore the files this turn changed';
          undo.addEventListener('click', () => vscode.postMessage({ type: 'undo', checkpoint: item.checkpoint }));
          msg.append(undo);
        } else if (item.undone) {
          msg.append(el('span', 'undone', 'changes undone'));
        }
        log.append(msg);
      } else if (item.kind === 'assistant') {
        if (item.text.trim()) log.append(reply(item));
      } else if (item.kind === 'tool') {
        const details = el('details', 'tool ' + item.status);
        if (openTools.has(item.callId)) details.open = true;
        details.addEventListener('toggle', () => {
          if (details.open) openTools.add(item.callId);
          else openTools.delete(item.callId);
        });
        const summary = el('summary');
        summary.append(el('span', 'mark', MARKS[item.status] || ''), el('span', 'name', item.tool), el('span', 'what', item.summary));
        if (item.change) {
          const btn = el('button', 'diff-btn', 'Diff');
          btn.type = 'button';
          btn.addEventListener('click', (event) => {
            event.preventDefault();
            event.stopPropagation();
            vscode.postMessage({ type: 'diff', callId: item.callId });
          });
          summary.append(btn);
        }
        details.append(summary);
        if (item.output) details.append(el('pre', 'output', item.output));
        log.append(details);
      } else if (item.kind === 'note') {
        if (item.source === 'steer') {
          log.append(el('div', 'note steer' + (item.pending ? ' pending' : ''), '↳ ' + item.text + (item.pending ? ' (sent)' : '')));
        } else {
          const text = item.text.length > 300 ? item.text.slice(0, 300) + '…' : item.text;
          log.append(el('div', 'note', '[' + item.source + '] ' + text));
        }
      } else if (item.kind === 'status') {
        log.append(el('div', item.error ? 'status error' : 'status', item.text));
      }
    }
    if (atBottom) log.scrollTop = log.scrollHeight;
  }

  function setRunning(value, activity) {
    running = value;
    stop.hidden = !value;
    send.textContent = value ? 'Steer' : 'Send';
    status.textContent = value ? (activity || 'Working') + '…' : '';
    status.classList.toggle('working', value);
  }

  function submit() {
    const text = input.value.trim();
    if (!text) return;
    vscode.postMessage({ type: 'send', text, attachContext: !contextRow.hidden && attach.checked });
    input.value = '';
  }

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    submit();
  });
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      submit();
    } else if (event.key === 'Escape' && running) {
      vscode.postMessage({ type: 'cancel' });
    }
  });
  stop.addEventListener('click', () => vscode.postMessage({ type: 'cancel' }));
  fresh.addEventListener('click', () => vscode.postMessage({ type: 'new' }));

  window.addEventListener('message', (event) => {
    const message = event.data;
    if (message.type === 'state') {
      setRunning(message.running, message.activity);
      render(message.items);
    } else if (message.type === 'status') {
      status.textContent = message.text;
    } else if (message.type === 'context') {
      contextRow.hidden = !message.label;
      contextLabel.textContent = message.label ? 'Attach ' + message.label : '';
      if (typeof message.enabled === 'boolean') attach.checked = message.enabled;
    }
  });
  vscode.postMessage({ type: 'ready' });
})();
