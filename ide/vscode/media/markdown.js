// Turns the Markdown a model writes into page elements. Text only ever becomes text nodes, so a
// reply cannot put markup or scripts in the page. Tested with Node (src/test/markdown.test.ts).
(function (root) {
  const INLINE = /(`+)([\s\S]+?)\1(?!`)|\*\*(?=\S)([\s\S]+?)\*\*|~~(?=\S)([\s\S]+?)~~|(?<![\w*])\*(?=[^\s*])([^*\n]+?)\*(?!\w)|(?<!\w)_(?=\S)([^_\n]+?)_(?!\w)|\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/;

  /** Inline marks, as strings and `{tag, kids}` nodes. */
  function inline(text) {
    const out = [];
    let rest = text;
    for (let m = INLINE.exec(rest); m; m = INLINE.exec(rest)) {
      if (m.index) out.push(rest.slice(0, m.index));
      if (m[2] !== undefined) out.push({ tag: 'code', kids: [m[2].replace(/^ (.+) $/s, '$1')] });
      else if (m[3] !== undefined) out.push({ tag: 'strong', kids: inline(m[3]) });
      else if (m[4] !== undefined) out.push({ tag: 'del', kids: inline(m[4]) });
      else if (m[5] !== undefined || m[6] !== undefined) out.push({ tag: 'em', kids: inline(m[5] ?? m[6]) });
      else if (m[7] !== undefined) out.push({ tag: 'a', href: m[8], kids: inline(m[7]) });
      else out.push({ tag: 'a', href: m[9], kids: [m[9]] });
      rest = rest.slice(m.index + m[0].length);
    }
    if (rest) out.push(rest);
    return out;
  }

  const FENCE = /^\s{0,3}(```+|~~~+)\s*([\w+#.-]*)/;
  const HEADING = /^(#{1,6})\s+(.+?)\s*#*$/;
  const ITEM = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/;
  const RULE = /^\s*([-*_])(\s*\1){2,}\s*$/;
  const TABLE = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)+\|?\s*$/;
  const indent = (line) => /^\s*/.exec(line)[0].length;
  const cells = (line) => line.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, '|'));

  /** The blocks of `text`, as `{tag, kids}` nodes. */
  function parse(text) {
    const lines = text.replace(/\r\n/g, '\n').split('\n');
    const out = [];
    let at = 0;
    const starts = (i) => FENCE.test(lines[i]) || HEADING.test(lines[i]) || ITEM.test(lines[i]) || RULE.test(lines[i]) || /^\s*>/.test(lines[i]);
    while (at < lines.length) {
      const line = lines[at];
      if (!line.trim()) { at++; continue; }
      const fence = FENCE.exec(line);
      if (fence) {
        const body = [];
        // A block still being written has no end yet.
        for (at++; at < lines.length && !lines[at].trim().startsWith(fence[1]); at++) body.push(lines[at]);
        at++;
        out.push({ tag: 'pre', lang: fence[2], kids: [body.join('\n')] });
        continue;
      }
      const heading = HEADING.exec(line);
      if (heading) {
        out.push({ tag: 'h' + Math.min(6, heading[1].length + 2), kids: inline(heading[2]) });
        at++;
        continue;
      }
      if (RULE.test(line)) { out.push({ tag: 'hr', kids: [] }); at++; continue; }
      if (/^\s*>/.test(line)) {
        const body = [];
        for (; at < lines.length && /^\s*>/.test(lines[at]); at++) body.push(lines[at].replace(/^\s*> ?/, ''));
        out.push({ tag: 'blockquote', kids: parse(body.join('\n')) });
        continue;
      }
      if (line.includes('|') && at + 1 < lines.length && TABLE.test(lines[at + 1])) {
        const row = (tag, l) => ({ tag: 'tr', kids: cells(l).map((c) => ({ tag, kids: inline(c) })) });
        const rows = [row('th', line)];
        for (at += 2; at < lines.length && lines[at].includes('|'); at++) rows.push(row('td', lines[at]));
        out.push({ tag: 'table', kids: rows });
        continue;
      }
      const first = ITEM.exec(line);
      if (first) {
        const base = first[1].length;
        const ordered = /\d/.test(first[2]);
        const list = { tag: ordered ? 'ol' : 'ul', kids: [] };
        if (ordered) list.start = parseInt(first[2], 10);
        while (at < lines.length) {
          const m = ITEM.exec(lines[at]);
          if (!m || m[1].length > base + 1 || m[1].length < base || /\d/.test(m[2]) !== ordered) break;
          const body = [m[3]];
          const inner = m[0].length - m[3].length;
          for (at++; at < lines.length; at++) {
            const next = lines[at];
            if (next.trim() ? indent(next) <= base + 1 && (starts(at) || !lines[at - 1].trim()) : !(at + 1 < lines.length && indent(lines[at + 1]) > base + 1)) break;
            body.push(next.slice(Math.min(inner, indent(next))));
          }
          // One line of text needs no paragraph of its own.
          const kids = parse(body.join('\n'));
          if (kids[0] && kids[0].tag === 'p') kids.splice(0, 1, ...kids[0].kids);
          list.kids.push({ tag: 'li', kids });
          let gap = at;
          while (gap < lines.length && !lines[gap].trim()) gap++;
          const again = gap < lines.length && ITEM.exec(lines[gap]);
          if (again && again[1].length === base) at = gap;
        }
        out.push(list);
        continue;
      }
      const body = [line];
      for (at++; at < lines.length && lines[at].trim() && !starts(at); at++) body.push(lines[at]);
      out.push({ tag: 'p', kids: inline(body.map((l) => l.trim()).join('\n')) });
    }
    return out;
  }

  function build(node) {
    if (typeof node === 'string') return document.createTextNode(node);
    const made = document.createElement(node.tag);
    if (node.href) made.href = node.href;
    if (node.start > 1) made.start = node.start;
    if (node.lang) made.dataset.lang = node.lang;
    made.append(...node.kids.map(build));
    return made;
  }

  root.rhMarkdown = { parse, elements: (text) => parse(text).map(build) };
})(globalThis);
