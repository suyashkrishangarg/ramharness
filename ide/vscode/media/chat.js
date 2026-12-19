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
  let running = false;

  function el(tag, cls, text) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  const MARKS = { running: '…', done: '✓', failed: '✗', denied: '⊘' };

  function render(items) {
    const atBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 40;
    log.replaceChildren();
    for (const item of items) {
      if (item.kind === 'user') {
        log.append(el('div', 'msg user', item.text));
      } else if (item.kind === 'assistant') {
        if (item.text.trim()) log.append(el('div', 'msg assistant', item.text));
      } else if (item.kind === 'tool') {
        const details = el('details', 'tool ' + item.status);
        const summary = el('summary');
        summary.append(el('span', 'mark', MARKS[item.status] || ''), el('span', 'name', item.tool), el('span', 'what', item.summary));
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

  function setRunning(value) {
    running = value;
    stop.hidden = !value;
    send.textContent = value ? 'Steer' : 'Send';
    status.textContent = value ? 'Working…' : '';
  }

  function submit() {
    const text = input.value.trim();
    if (!text) return;
    vscode.postMessage({ type: 'send', text });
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
      render(message.items);
      setRunning(message.running);
    } else if (message.type === 'status') {
      status.textContent = message.text;
    }
  });
  vscode.postMessage({ type: 'ready' });
})();
