// The app's own tool rules: two comma separated lists in Claude Code's form, shown as rows.

export interface ToolRule {
  allow: boolean;
  text: string;
}

/** What a rule can be about, in words. `hint` is there when it takes a pattern. */
export const RULE_TOOLS = [
  { name: 'Bash', label: 'Commands', hint: 'git status:*' },
  { name: 'Read', label: 'Reading files', hint: 'docs/**' },
  { name: 'Edit', label: 'Changing files', hint: 'src/**' },
  { name: 'WebFetch', label: 'Opening web pages', hint: 'domain:example.com' },
  { name: 'WebSearch', label: 'Searching the web' },
] as const;

/** Splits at commas outside brackets: `Bash(git log a,b), Read` is two rules. */
export function splitRules(list: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let from = 0;
  for (let i = 0; i <= list.length; i++) {
    const c = list[i];
    if (c === '(') depth++;
    else if (c === ')') depth = Math.max(0, depth - 1);
    else if (c === undefined || (c === ',' && depth === 0)) {
      const rule = list.slice(from, i).trim();
      if (rule) out.push(rule);
      from = i + 1;
    }
  }
  return out;
}

export function rulesOf(allowed: string, denied: string): ToolRule[] {
  return [
    ...splitRules(denied).map((text) => ({ allow: false, text })),
    ...splitRules(allowed).map((text) => ({ allow: true, text })),
  ];
}

/** The two lists the settings keep. A rule that is there already is not added twice. */
export function listsOf(rules: ToolRule[]): { allowedTools: string; disallowedTools: string } {
  const list = (allow: boolean) => [...new Set(rules.filter((r) => r.allow === allow).map((r) => r.text))].join(', ');
  return { allowedTools: list(true), disallowedTools: list(false) };
}

/** `Bash(git status:*)` in words: "Commands: git status…". A rule typed in another form stays as it is. */
export function ruleLabel(text: string): string {
  const m = /^(\w+)(?:\(([\s\S]*)\))?$/.exec(text);
  const tool = RULE_TOOLS.find((t) => t.name.toLowerCase() === m?.[1].toLowerCase());
  if (!m || !tool) return text;
  return m[2] ? `${tool.label}: ${m[2]}` : tool.label;
}
