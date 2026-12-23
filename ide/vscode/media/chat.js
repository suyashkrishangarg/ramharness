// The chat view's page. It only shows the state the extension posts and sends back what the
// user did; the session logic lives in the extension.
(function () {
  const vscode = acquireVsCodeApi();
  const $ = (id) => document.getElementById(id);
  const log = $('log');
  const status = $('status');
  const asks = $('asks');
  const input = $('input');
  const send = $('send');
  const stop = $('stop');
  const attach = $('attach');
  const menu = $('menu');
  const model = $('model');
  const mode = $('mode');
  const openTools = new Set();
  let running = false;
  let attached = true;

  function el(tag, cls, ...inside) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    node.append(...inside.filter((part) => part !== undefined && part !== ''));
    return node;
  }
  function button(cls, text, run) {
    const node = el('button', cls, text);
    node.type = 'button';
    node.addEventListener('click', run);
    return node;
  }

  // ---- the chat -----------------------------------------------------------

  const MARKS = { running: '…', done: '✓', failed: '✗', denied: '⊘' };
  const SAID = { running: 'running', done: 'done', failed: 'failed', denied: 'not allowed' };
  const STARTS = ['Explain how this project is put together', 'Look for bugs in the open file', 'Write tests for '];

  /** A quiet start: the mark, chats to go on with, or ways to begin. */
  function welcome(past) {
    const mark = el('img', 'empty-mark');
    mark.src = document.body.dataset.mark || '';
    mark.alt = '';
    const list = el('div', 'starts');
    if (past.length) {
      list.append(el('h2', '', 'Go on with'));
      for (const chat of past) {
        const row = button('start', el('span', 'what', chat.title), () => vscode.postMessage({ type: 'open', id: chat.id }));
        row.append(el('span', 'when', chat.when));
        list.append(row);
      }
    } else {
      list.append(el('h2', '', 'Try'));
      for (const text of STARTS) list.append(button('start', text.trim() + (text.endsWith(' ') ? '…' : ''), () => fill(text)));
    }
    return el('div', 'empty', mark, el('h1', 'empty-title', 'What are we building?'), el('p', 'empty-hint', 'Ask about this folder, or say what to change.'), list);
  }

  function tool(item) {
    const details = el('details');
    details.open = openTools.has(item.callId);
    details.addEventListener('toggle', () => (details.open ? openTools.add(item.callId) : openTools.delete(item.callId)));
    const mark = el('span', 'mark', MARKS[item.status] || '');
    mark.setAttribute('role', 'img');
    mark.setAttribute('aria-label', SAID[item.status] || '');
    const what = el('span', item.command ? 'what says' : 'what', item.summary === item.tool ? '' : item.summary);
    what.title = item.command || item.summary;
    const summary = el('summary', '', mark, el('span', 'name', item.verb), what);
    details.append(summary);
    if (item.command) details.append(el('pre', 'output command', item.command));
    if (item.output) details.append(el('pre', 'output', item.output));
    const node = el('div', 'tool ' + item.status, details);
    if (item.change && item.status !== 'denied') {
      const diff = button('small', 'Diff', () => vscode.postMessage({ type: 'diff', callId: item.callId }));
      diff.title = 'Show the change to ' + item.summary;
      node.append(diff);
    }
    return node;
  }

  function user(item) {
    const node = el('div', 'msg user', item.from ? el('span', 'from', item.from) : '', item.text);
    if (item.undone) node.append(el('span', 'undone', 'Changes undone'));
    else if (item.checkpoint && !running) {
      // Restores the checkpoint taken before the turn's first change.
      const undo = button('small', 'Undo changes', () => vscode.postMessage({ type: 'undo', checkpoint: item.checkpoint }));
      undo.title = 'Put back the files this turn changed';
      node.append(undo);
    }
    return node;
  }

  function draw(item) {
    if (item.kind === 'user') return user(item);
    if (item.kind === 'tool') return tool(item);
    if (item.kind === 'assistant') {
      const node = el('div', 'msg assistant');
      node.append(...rhMarkdown.elements(item.text));
      node.hidden = !item.text.trim();
      return node;
    }
    if (item.kind === 'note') {
      if (item.source === 'steer') return el('div', 'note steer' + (item.pending ? ' pending' : ''), '↳ ' + item.text + (item.pending ? ' (sent)' : ''));
      return el('div', 'note', item.text.length > 300 ? item.text.slice(0, 300) + '…' : item.text);
    }
    return el('div', item.error ? 'status error' : 'status', item.text);
  }

  // What stands in the log. Only what changed is drawn again, so a selection and an open
  // tool stay as they are while a reply comes in.
  let drawn = [];
  function render(items, past) {
    const atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 40;
    const next = items.length ? items : [{ kind: 'welcome', past }];
    next.forEach((item, i) => {
      const sign = JSON.stringify(item) + (item.kind === 'user' && item.checkpoint ? running : '');
      if (drawn[i] && drawn[i].sign === sign) return;
      const node = item.kind === 'welcome' ? welcome(past) : draw(item);
      if (drawn[i]) drawn[i].node.replaceWith(node);
      else log.append(node);
      drawn[i] = { sign, node };
    });
    for (const extra of drawn.splice(next.length)) extra.node.remove();
    if (atEnd) log.scrollTop = log.scrollHeight;
  }

  // ---- what it asks -------------------------------------------------------

  let asked = '';
  function renderAsks(approvals) {
    const ids = approvals.map((a) => a.id).join();
    if (ids === asked) return;
    asked = ids;
    asks.replaceChildren(...approvals.map(card));
  }

  function card(a) {
    const title = a.shell ? 'Run this command?' : a.change ? 'Make this change?' : 'Allow ' + a.tool.replace(/_/g, ' ') + '?';
    const answer = (allow, always) => () => {
      vscode.postMessage({ type: 'approve', id: a.id, allow, always });
      input.focus();
    };
    const node = el('section', 'ask', el('h2', '', title));
    node.setAttribute('role', 'alertdialog');
    node.setAttribute('aria-label', title);
    if (a.purpose) node.append(el('p', '', a.purpose));
    node.append(el('pre', 'output', a.summary));
    if (a.change) node.append(button('small', 'Look at the diff', () => vscode.postMessage({ type: 'diff', callId: 'approval-' + a.id })));
    const allow = button('primary', 'Allow once', answer(true));
    allow.title = 'Alt+Y';
    const deny = button('secondary', 'Deny', answer(false));
    deny.title = 'Alt+N';
    node.append(el('div', 'row', allow, button('secondary', a.shell ? 'Allow commands in this chat' : 'Allow in this chat', answer(true, true)), deny));
    return node;
  }

  document.addEventListener('keydown', (event) => {
    if (!event.altKey || !asks.firstChild) return;
    const at = { KeyY: 0, KeyN: 2 }[event.code];
    if (at === undefined) return;
    event.preventDefault();
    asks.firstChild.querySelectorAll('.row button')[at].click();
  });

  // ---- the message box ----------------------------------------------------

  function fit() {
    input.style.height = 'auto';
    input.style.height = Math.min(input.scrollHeight + 2, 220) + 'px';
  }
  function fill(text) {
    input.value = text;
    input.focus();
    fit();
  }

  function submit() {
    const text = input.value.trim();
    if (!text) return;
    vscode.postMessage({ type: 'send', text, attachContext: !attach.hidden && attached });
    input.value = '';
    closeMenu();
    fit();
  }

  function setAttached(on) {
    attached = on;
    attach.setAttribute('aria-pressed', String(on));
    attach.title = on ? 'Goes with your message. Click to leave it out.' : 'Left out. Click to send it with your message.';
  }

  // `/` at the start lists commands and skills; `@` lists files.
  let commands;
  let rows = [];
  let chosen = 0;
  let word = null;

  function wordAt() {
    const before = input.value.slice(0, input.selectionStart);
    const hit = /^\/(\S*)$/.exec(before) || /(?:^|\s)@(\S*)$/.exec(before);
    if (!hit) return null;
    return { kind: hit[0].startsWith('/') ? 'command' : 'file', query: hit[1], from: before.length - hit[1].length };
  }

  function suggest() {
    word = wordAt();
    if (!word) return closeMenu();
    if (word.kind === 'file') return vscode.postMessage({ type: 'files', query: word.query });
    if (!commands) {
      commands = [];
      vscode.postMessage({ type: 'commands' });
    }
    const like = word.query.toLowerCase();
    const starts = (c) => (c.name.toLowerCase().startsWith(like) ? 0 : 1);
    show(
      commands
        .filter((c) => c.name.toLowerCase().includes(like))
        .sort((a, b) => starts(a) - starts(b))
        .map((c) => ({ text: c.name, label: '/' + c.name, detail: c.description })),
    );
  }

  function show(list) {
    rows = list.slice(0, 12);
    chosen = 0;
    menu.hidden = !rows.length;
    menu.replaceChildren(
      ...rows.map((row, i) => {
        const node = el('div', 'option', el('span', 'name', row.label), el('span', 'what', row.detail || ''));
        node.id = 'option-' + i;
        node.setAttribute('role', 'option');
        node.addEventListener('mousedown', (event) => {
          event.preventDefault();
          take(i);
        });
        return node;
      }),
    );
    mark();
  }
  function mark() {
    [...menu.children].forEach((node, i) => node.setAttribute('aria-selected', String(i === chosen)));
    if (rows.length) input.setAttribute('aria-activedescendant', 'option-' + chosen);
    if (menu.children[chosen]) menu.children[chosen].scrollIntoView({ block: 'nearest' });
  }
  function closeMenu() {
    rows = [];
    menu.hidden = true;
    input.removeAttribute('aria-activedescendant');
  }
  function take(i) {
    input.setRangeText(rows[i].text + ' ', word.from, input.selectionStart, 'end');
    closeMenu();
    input.focus();
    fit();
  }

  $('form').addEventListener('submit', (event) => {
    event.preventDefault();
    submit();
  });
  input.addEventListener('input', () => {
    fit();
    suggest();
  });
  input.addEventListener('blur', closeMenu);
  input.addEventListener('keydown', (event) => {
    if (event.isComposing) return;
    if (!menu.hidden) {
      const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
      if (step) {
        chosen = (chosen + step + rows.length) % rows.length;
        mark();
      } else if (event.key === 'Tab' || (event.key === 'Enter' && !event.shiftKey)) take(chosen);
      else if (event.key === 'Escape') closeMenu();
      else return;
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      submit();
    } else if (event.key === 'Escape' && running) vscode.postMessage({ type: 'cancel' });
  });
  stop.addEventListener('click', () => vscode.postMessage({ type: 'cancel' }));
  attach.addEventListener('click', () => setAttached(!attached));
  model.addEventListener('click', () => vscode.postMessage({ type: 'model' }));
  mode.addEventListener('click', () => vscode.postMessage({ type: 'mode' }));

  // ---- the extension ------------------------------------------------------

  let configured;
  window.addEventListener('message', ({ data }) => {
    if (data.type === 'state') {
      running = data.running;
      stop.hidden = !running;
      send.textContent = running ? 'Steer' : 'Send';
      send.title = running ? 'It reads this at its next step (Enter)' : 'Send (Enter)';
      status.textContent = data.approvals.length ? 'Waiting for your answer' : running ? (data.activity || 'Working') + '…' : '';
      status.className = running && !data.approvals.length ? 'working' : '';
      model.textContent = data.model;
      model.title = 'Model: ' + (data.modelTitle || data.model);
      mode.textContent = data.mode;
      render(data.items, data.past);
      renderAsks(data.approvals);
      send.className = data.approvals.length ? 'secondary' : 'primary';
    } else if (data.type === 'status') {
      status.textContent = data.text;
      status.className = data.error ? 'error' : '';
    } else if (data.type === 'unsent') {
      if (!input.value) fill(data.text);
    } else if (data.type === 'context') {
      attach.hidden = !data.label;
      attach.textContent = data.label;
      if (data.enabled !== configured) setAttached((configured = data.enabled));
    } else if (data.type === 'commands') {
      commands = data.commands;
      if (word && word.kind === 'command') suggest();
    } else if (data.type === 'files' && word && word.kind === 'file' && word.query === data.query) {
      show(data.files.map((path) => ({ text: path, label: path.split('/').pop(), detail: path })));
    }
  });
  vscode.postMessage({ type: 'ready' });
})();
