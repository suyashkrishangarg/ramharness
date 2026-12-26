// Runs in a world of its own beside the page's scripts, which cannot see or
// change it. It writes the page down as lines of text; what can be used has a
// number that stays the same as long as the element lives.
(() => {
  if (globalThis.ramharness) return;
  const numbers = new WeakMap();
  const elements = new Map();
  const signs = new Map();
  let last = 0;
  // Sites draw their boxes anew all the time. What looks and is called the
  // same, and stands where the old one is gone, keeps the number.
  const sign = (el) => {
    const name = /^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName) ? fieldName(el) : named(el) || tidy(el.textContent);
    return name && [el.tagName, el.type || '', el.getAttribute('role') || '', el.getAttribute('href') || '', name.slice(0, 120)].join('|');
  };
  const number = (el) => {
    if (!numbers.has(el)) {
      const mark = sign(el);
      const known = mark && signs.get(mark);
      const twice = known && elements.get(known)?.deref()?.isConnected;
      const id = known && !twice ? known : ++last;
      numbers.set(el, id);
      elements.set(id, new WeakRef(el));
      // Of two that look alike, such as the buttons in a list, none is meant.
      if (mark) signs.set(mark, twice || known === 0 ? 0 : id);
    }
    return numbers.get(el);
  };
  const tidy = (text) => (text || '').replace(/[\s\u200b-\u200f\u00ad]+/g, ' ').trim();
  const short = (text, most) => (text.length > most ? text.slice(0, most - 1) + '…' : text);
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK', 'CANVAS', 'VIDEO', 'AUDIO', 'OBJECT', 'EMBED']);
  const ROLES = new Set(['button', 'link', 'checkbox', 'radio', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'option', 'combobox', 'switch', 'textbox', 'searchbox', 'slider', 'spinbutton', 'treeitem']);

  const seen = (el) => el.checkVisibility({ visibilityProperty: true, contentVisibilityAuto: true });
  // Passwords, one-time codes and cards are the user's own to type.
  const secret = (el) => {
    if (el.tagName !== 'INPUT' && el.tagName !== 'TEXTAREA') return false;
    const hint = `${el.autocomplete || ''} ${el.name || ''} ${el.id || ''} ${el.getAttribute('aria-label') || ''} ${el.placeholder || ''}`;
    return el.type === 'password'
      || /\bcc-(number|csc|exp)|one-time-code|(current|new)-password/i.test(el.autocomplete || '')
      || /card.?(number|num|no)\b|\bcvv\b|\bcvc\b|\bcsc\b|security.?code|\botp\b|\bupi.?pin\b/i.test(hint);
  };
  const byIds = (el, ids) => tidy(ids.split(/\s+/).map((id) => el.getRootNode().getElementById?.(id)?.textContent || '').join(' '));
  const named = (el) => {
    const label = el.getAttribute('aria-labelledby');
    return tidy((label && byIds(el, label)) || el.getAttribute('aria-label') || '');
  };
  const fieldName = (el) => named(el)
    || tidy(el.labels?.[0]?.innerText) || tidy(el.placeholder) || tidy(el.title) || tidy(el.name);
  const picture = (el) => {
    const img = el.querySelector?.('img[alt], [aria-label], svg title');
    return img ? tidy(img.getAttribute('alt') || img.getAttribute('aria-label') || img.textContent) : '';
  };
  const nameOf = (el) => {
    if (/^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName)) {
      return /^(submit|button|reset|image)$/.test(el.type) ? tidy(el.value || el.alt) || named(el) : fieldName(el);
    }
    return named(el) || tidy(el.innerText) || picture(el) || tidy(el.title);
  };

  const hintOf = (el) => tidy(el.id || el.getAttribute('data-testid') || el.getAttribute('data-aut-id'));

  const kindOf = (el, style, parentStyle) => {
    const role = el.getAttribute('role');
    switch (el.tagName) {
      case 'A': if (el.hasAttribute('href')) return role && ROLES.has(role) ? role : 'link'; break;
      case 'BUTTON': case 'SUMMARY': return role && ROLES.has(role) ? role : 'button';
      case 'SELECT': return 'list';
      case 'TEXTAREA': return 'text box';
      case 'INPUT':
        if (el.type === 'hidden') return null;
        if (/^(submit|button|reset|image)$/.test(el.type)) return 'button';
        if (/^(checkbox|radio|file|date|time|month|week|number|range|color)$/.test(el.type)) return el.type;
        return 'text box';
      case 'LABEL': {
        const control = el.control;
        if (control && /^(checkbox|radio|file)$/.test(control.type) && !usable(control)) return control.type;
        return null;
      }
      case 'OPTION': return null;
    }
    if (el.isContentEditable && !el.parentElement?.isContentEditable) return 'text box';
    if (role && ROLES.has(role)) return role;
    if (el.hasAttribute('onclick')) return 'button';
    // Many sites make buttons of plain boxes; the hand pointer gives them away.
    if (style.cursor === 'pointer' && parentStyle && parentStyle.cursor !== 'pointer' && el.tagName !== 'BODY') return 'button';
    return null;
  };
  const usable = (el) => {
    const box = el.getBoundingClientRect();
    return seen(el) && box.width > 2 && box.height > 2 && getComputedStyle(el).opacity !== '0';
  };
  // Moved off the page or see-through: shortcuts that only a keyboard reaches.
  const outOfSight = (el, style) => {
    if (style.position !== 'absolute' && style.position !== 'fixed') return false;
    if (el.matches('input, select, textarea, label') || el.querySelector('input:not([type=hidden]), select, textarea')) return false;
    if (style.opacity === '0') return true;
    const box = el.getBoundingClientRect();
    return box.width > 0 && (box.right + scrollX <= 0 || box.bottom + scrollY <= 0);
  };
  const state = (el, kind) => {
    const box = el.tagName === 'LABEL' ? el.control : el;
    const parts = [];
    if (kind === 'checkbox' || kind === 'radio' || kind === 'switch') {
      parts.push((box.checked ?? box.getAttribute('aria-checked') === 'true') ? 'on' : 'off');
    }
    if (box.getAttribute('aria-selected') === 'true' || box.getAttribute('aria-current')) parts.push('selected');
    if (box.getAttribute('aria-expanded') === 'true') parts.push('open');
    if (box.disabled || box.getAttribute('aria-disabled') === 'true') parts.push('disabled');
    if (box.required && !box.value) parts.push('required');
    if (box.getAttribute('aria-invalid') === 'true') parts.push('invalid');
    return parts.length ? ' ' + parts.join(' ') : '';
  };

  const write = (start) => {
    const lines = [];
    const links = new Map();
    let line = '';
    const end = () => {
      const text = tidy(line).replace(/^\| | \|$/g, '');
      if (text && !/^[|#\s]+$/.test(text) && text !== lines[lines.length - 1]) lines.push(short(text, 600));
      line = '';
    };
    const visit = (node, parentStyle, quiet) => {
      if (lines.length > 6000) return;
      if (node.nodeType === Node.TEXT_NODE) {
        line += node.data;
        return;
      }
      if (node.nodeType !== Node.ELEMENT_NODE || SKIP.has(node.tagName)) return;
      const el = node;
      if (el.tagName === 'BR') return end();
      if (el.tagName === 'IFRAME') {
        let inner = null;
        try { inner = el.contentDocument?.body; } catch { /* another site's */ }
        if (!usable(el)) return;
        end();
        if (inner && inner.childNodes.length) visit(inner, null, false);
        else if (el.src && /^https?:/.test(el.src)) line = `(a part from ${new URL(el.src).host}, which cannot be read here)`;
        return end();
      }
      const style = getComputedStyle(el);
      if (style.display !== 'contents' && !seen(el)) return;
      if (el.tagName === 'svg' || el.tagName === 'IMG') {
        const alt = tidy(el.getAttribute('alt') || el.getAttribute('aria-label') || '');
        if (alt.length > 3 && !quiet && el.tagName === 'IMG' && el.width > 60) line += ` (picture: ${short(alt, 100)}) `;
        return;
      }
      if (outOfSight(el, style)) return;
      const kind = kindOf(el, style, parentStyle);
      if (!kind && el.getAttribute('aria-hidden') === 'true') return;
      const block = !/^(inline|contents|ruby)/.test(style.display);
      const cell = /^(TD|TH)$/.test(el.tagName);
      if (cell) line += ' | ';
      else if (block) end();
      const heading = /^H[1-4]$/.test(el.tagName) ? Number(el.tagName[1]) : 0;
      if (heading) line = '#'.repeat(heading) + ' ';
      if (kind) {
        const id = number(el);
        // A bare number is a link, the most common kind.
        const tag = `[${id}${kind === 'link' ? '' : ` ${kind}`}${state(el, kind)}]`;
        if (/^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName) && kind !== 'button') {
          // A label that can be read stands before it already.
          const label = el.labels?.[0];
          const name = label && seen(label) && !named(el) ? '' : fieldName(el);
          line += ` ${tag} ${short(name, 100)}`;
          if (el.tagName === 'SELECT') {
            line += `: ${short(tidy(el.selectedOptions[0]?.text), 60)} (${el.options.length} options)`;
          } else if (!/^(checkbox|radio|file)$/.test(kind)) {
            line += secret(el) ? (el.value ? ': filled in' : ': for the user to fill in') : el.value ? `: "${short(tidy(el.value), 120)}"` : '';
          }
          line += ' ';
          if (block) end();
          return;
        }
        // An icon without a name in a row that can be clicked is a part of the row.
        const nested = [...el.querySelectorAll('a[href], button, input, select, textarea, [role=button]')]
          .some((inner) => /^(INPUT|SELECT|TEXTAREA)$/.test(inner.tagName) || nameOf(inner) || hintOf(inner));
        const name = short(nested ? named(el) : nameOf(el), 300);
        if (kind === 'link') {
          const known = links.get(el.href);
          // The picture, the title and the price of one thing often link to
          // the same place: once is enough.
          if (known !== undefined && (!name || known.includes(name.replace(/\W*(\.\.\.|…)$/, '')))) return void (block && !cell && end());
          if (!name && !nested || /^skip to\b/i.test(name) && el.hash) return;
          links.set(el.href, (known || '') + name);
        } else if (!name && !nested && !tidy(el.innerText)) {
          const hint = hintOf(el);
          if (quiet && !hint) return;
          line += ` ${tag} (no name${hint ? '; ' + short(hint, 40) : ''}) `;
          return;
        }
        line += ` ${tag} `;
        if (!nested) {
          line += name + ' ';
          if (block && !cell) end();
          return;
        }
      }
      if (/^(NAV|FOOTER)$/.test(el.tagName) || /^(navigation|contentinfo)$/.test(el.getAttribute('role') || '')) {
        const count = el.querySelectorAll('a[href]').length;
        if (count > 12 && start === document.body) {
          end();
          line = `[${number(el)} menu] ${count} links left out; read it by its number`;
          // The search box of a shop is often a part of its menu.
          const fields = boxes(el);
          if (fields.length) line += `. In it: ${fields.join(', ')}`;
          return end();
        }
      }
      // The filters beside a list of results would push it off the first look.
      if (block && start === document.body && el.tagName !== 'BODY') {
        const boxes = el.querySelectorAll('input[type=checkbox]').length;
        if (boxes > 15 && !el.querySelector('textarea, [required]') && el.innerText.length < boxes * 80) {
          end();
          line = `[${number(el)} filters] ${boxes} choices left out, such as ${short(tidy(el.innerText), 150)}; read it by its number`;
          return end();
        }
      }
      const root = el.shadowRoot || el;
      for (const child of root.tagName === 'SLOT' ? root.assignedNodes({ flatten: true }) : root.childNodes) visit(child, style, quiet || !!kind);
      if (block && !cell) end();
    };
    visit(start, null, false);
    end();
    return lines;
  };

  // What lies over the page and has to be dealt with first.
  // Sites call side panels dialogs too: a real one floats, and is in front.
  const cover = () => {
    for (const el of document.querySelectorAll('dialog[open], [aria-modal=true], [role=dialog], [role=alertdialog]')) {
      const box = el.getBoundingClientRect();
      if (!usable(el) || box.width * box.height < 20000) continue;
      let floats = el.matches(':modal');
      for (let up = el; up && !floats; up = up.parentElement) floats = getComputedStyle(up).position === 'fixed';
      const x = (Math.max(box.left, 0) + Math.min(box.right, innerWidth)) / 2;
      const y = (Math.max(box.top, 0) + Math.min(box.bottom, innerHeight)) / 2;
      const hit = el.getRootNode().elementFromPoint?.(x, y);
      if (floats && hit && (el.contains(hit) || hit.contains(el))) return el;
    }
    return null;
  };
  // Whether the page says itself that more is on its way.
  const busy = (lines) => lines.length < 3
    || lines.some((line) => line.length < 60 && /^(\W*)(loading|please wait|searching|fetching|just a moment|hold on)\b/i.test(line))
    || [...document.querySelectorAll('[aria-busy=true], [role=progressbar]:not([aria-valuenow])')].some(usable);
  const boxes = (from) => [...(from || document).querySelectorAll('input, textarea, [contenteditable=true], [role=textbox], [role=searchbox]')]
    .filter((el) => usable(el) && kindOf(el, getComputedStyle(el), null) === 'text box').slice(0, 8)
    .map((el) => `[${number(el)} text box] ${short(fieldName(el), 60)}`);
  const get = (id) => {
    const here = () => {
      const el = elements.get(id)?.deref();
      return el?.isConnected ? el : null;
    };
    // Gone: what was drawn anew in its place gets its number by a new look.
    if (!here() && elements.has(id) && document.body) write(document.body);
    return here();
  };
  const place = (el) => {
    const boxes = [...el.getClientRects()].filter((box) => box.width > 1 && box.height > 1);
    const box = boxes[0] || el.getBoundingClientRect();
    let x = box.left + box.width / 2;
    let y = box.top + box.height / 2;
    const inner = { x, y };
    for (let view = el.ownerDocument.defaultView; view && view !== window; view = view.parent) {
      const frame = view.frameElement?.getBoundingClientRect();
      if (!frame) break;
      x += frame.left;
      y += frame.top;
    }
    return { x, y, inner, empty: box.width < 1 || box.height < 1 };
  };
  const form = (el) => (el.form || el.closest('form'))?.querySelector('[type=submit], button:not([type=button])');

  const veiled = new Map();

  globalThis.ramharness = {
    page() {
      const over = cover();
      const lines = document.body ? write(document.body) : [];
      return { url: location.href, title: tidy(document.title), over: over ? write(over) : [], lines, busy: busy(lines) };
    },
    part(id) {
      const el = get(id);
      if (!el) return null;
      const link = el.closest('a[href]') || el.querySelector('a[href]');
      return { lines: write(el), link: link ? link.href : null };
    },
    // Where to click, and what is there.
    aim(id) {
      const el = get(id);
      if (!el) return { gone: true };
      el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      const spot = place(el);
      const root = el.getRootNode();
      const hit = root.elementFromPoint?.(spot.inner.x, spot.inner.y);
      const label = el.tagName === 'LABEL' ? el : el.labels?.[0];
      const free = !hit || hit === el || el.contains(hit) || hit.contains(el) || label?.contains(hit) || hit.getRootNode() !== root;
      return { x: spot.x, y: spot.y, empty: spot.empty, covered: free ? null : short(nameOf(hit) || hit.tagName.toLowerCase(), 80), name: short(nameOf(el), 200), disabled: !!el.disabled, file: el.type === 'file' || el.control?.type === 'file' };
    },
    press(id) { get(id)?.click(); },
    // Makes a field ready for typing: 'typed' when its value is set here.
    fill(id, text) {
      const el = get(id);
      if (!el) return { gone: true };
      const field = el.tagName === 'LABEL' ? el.control : el;
      if (secret(field)) return { secret: true };
      const typed = (field.tagName === 'INPUT' && /^(text|search|email|tel|url)$/.test(field.type)) || field.tagName === 'TEXTAREA' || field.isContentEditable;
      const inside = !typed && !/^(INPUT)$/.test(field.tagName) && field.querySelector?.('input, textarea, [contenteditable]');
      if (inside) return globalThis.ramharness.fill(number(inside), text);
      if (!typed && field.tagName !== 'INPUT') return { unfit: true, boxes: boxes() };
      field.scrollIntoView({ block: 'center', behavior: 'instant' });
      field.focus();
      if (!typed) {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, text);
        field.dispatchEvent(new Event('input', { bubbles: true }));
        field.dispatchEvent(new Event('change', { bubbles: true }));
        return { done: true, value: field.value };
      }
      if (field.isContentEditable) document.execCommand('selectAll');
      else field.select?.();
      return { submit: tidy(form(field) && nameOf(form(field))) };
    },
    focused() {
      const el = document.activeElement;
      if (!el || el === document.body) return {};
      const button = /^(BUTTON|A)$/.test(el.tagName) ? el : form(el);
      return { secret: secret(el), submit: button ? short(nameOf(button), 200) : '' };
    },
    choose(id, wanted) {
      const el = get(id);
      if (!el) return { gone: true };
      if (el.tagName !== 'SELECT') return { unfit: true };
      const options = [...el.options];
      const want = tidy(wanted).toLowerCase();
      const found = options.find((o) => tidy(o.text).toLowerCase() === want || o.value.toLowerCase() === want)
        || options.find((o) => want && tidy(o.text).toLowerCase().includes(want));
      if (!found) return { options: options.slice(0, 60).map((o) => tidy(o.text)) };
      el.value = found.value;
      el.dispatchEvent(new Event('input', { bubbles: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return { done: tidy(found.text) };
    },
    // Hides what the user typed for themselves while a picture is taken.
    veil(on) {
      for (const el of document.querySelectorAll('input, textarea')) {
        if (!on) { if (veiled.has(el)) el.style.filter = veiled.get(el); } else if (secret(el) && el.value) {
          veiled.set(el, el.style.filter);
          el.style.filter = 'opacity(0)';
        }
      }
      if (!on) veiled.clear();
    },
    field(id) {
      const el = get(id);
      return el?.tagName === 'LABEL' ? el.control : el;
    },
    // The page, or the list around `id` or in the dialog in front.
    scroll(down, id) {
      const rolls = (el) => el.scrollHeight > el.clientHeight + 8 && /auto|scroll/.test(getComputedStyle(el).overflowY);
      const over = id ? null : cover();
      let box = id ? get(id) : over && [over, ...over.querySelectorAll('*')].find(rolls);
      while (box && !rolls(box)) box = box.parentElement;
      if (box && box !== document.body && box !== document.documentElement) {
        const top = box.scrollTop;
        box.scrollBy({ top: down * box.clientHeight * 0.85, behavior: 'instant' });
        return box.scrollTop !== top;
      }
      const before = scrollY;
      scrollBy({ top: down * innerHeight * 0.85, behavior: 'instant' });
      return scrollY !== before;
    },
    // Waits until the page has been still for a moment.
    still(calm, most) {
      return new Promise((resolve) => {
        const begun = performance.now();
        let last = begun;
        const watch = new MutationObserver(() => { last = performance.now(); });
        watch.observe(document, { subtree: true, childList: true, characterData: true });
        const look = setInterval(() => {
          const now = performance.now();
          if ((document.readyState !== 'loading' && now - last > calm) || now - begun > most) {
            clearInterval(look);
            watch.disconnect();
            resolve(true);
          }
        }, 60);
      });
    },
  };
})();
