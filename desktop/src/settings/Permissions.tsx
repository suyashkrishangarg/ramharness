// What the agent may do, and the settings files behind it.
import { useState } from 'react';
import { joinPath } from '../lib/bridge';
import { RULE_TOOLS, listsOf, ruleLabel, rulesOf } from '../lib/rules';
import { type PermissionMode } from '../lib/settings';
import { useStore } from '../lib/store';
import { Row, Switch } from '../components/common';
import { MODES } from '../components/Composer';
import * as Icon from '../components/icons';
import { Loading, Page, Section, useCli } from './parts';
import { JsonFile } from './Files';

/** What the agent may always or never do, as rows. */
function ToolRules() {
  const s = useStore();
  const [allow, setAllow] = useState(true);
  const [tool, setTool] = useState<string>(RULE_TOOLS[0].name);
  const [pattern, setPattern] = useState('');
  const rules = rulesOf(s.settings.allowedTools, s.settings.disallowedTools);
  const picked = RULE_TOOLS.find((t) => t.name === tool);
  const hint = picked && 'hint' in picked ? picked.hint : '';
  const add = () => {
    const about = hint ? pattern.trim() : '';
    s.update(listsOf([...rules, { allow, text: about ? `${tool}(${about})` : tool }]));
    setPattern('');
  };
  return (
    <Section title="Tool rules for this app" lead="A Never rule beats an Always rule. A star stands for anything.">
      {rules.map((rule, i) => (
        <div className="list-item" key={`${rule.allow}${rule.text}`}>
          <div className="lbl"><b><span className={`tag ${rule.allow ? 'ok' : 'bad'}`}>{rule.allow ? 'Always' : 'Never'}</span> {ruleLabel(rule.text)}</b></div>
          <button className="icon-btn sm" title={`Remove the rule ${rule.text}`} onClick={() => s.update(listsOf(rules.filter((_, j) => j !== i)))}><Icon.X size={13} /></button>
        </div>
      ))}
      <form className="rule-new" onSubmit={(e) => { e.preventDefault(); add(); }}>
        <select className="select" aria-label="Always or never" value={allow ? 'allow' : 'deny'} onChange={(e) => setAllow(e.target.value === 'allow')}>
          <option value="allow">Always allow</option>
          <option value="deny">Never allow</option>
        </select>
        <select className="select" aria-label="What the rule is about" value={tool} onChange={(e) => setTool(e.target.value)}>
          {RULE_TOOLS.map((t) => <option key={t.name} value={t.name}>{t.label}</option>)}
        </select>
        {hint && <input className="input" aria-label="Only for" placeholder={`All, or only ${hint}`} value={pattern} onChange={(e) => setPattern(e.target.value)} />}
        <button className="btn sm" type="submit">Add</button>
      </form>
    </Section>
  );
}

export function Permissions() {
  const s = useStore();
  const v = s.settings;
  const rules = useCli<{ rules: { decision?: string; rule?: string; source?: string; entry?: string }[]; notes: string[] }>(['permissions']);
  return (
    <Page title="Permissions" lead="What the agent may do without asking. Each chat can change its mode in the message box.">
      <Section title="New chats">
        <Row title="Mode" desc={MODES.find((m) => m.id === v.permissionMode)?.desc}>
          <select className="select" value={v.permissionMode} onChange={(e) => s.update({ permissionMode: e.target.value as PermissionMode })}>
            {MODES.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
          </select>
        </Row>
        <Row title="Plan first" desc="New chats start in plan mode: read, then propose.">
          <Switch on={v.planByDefault} onChange={(x) => s.update({ planByDefault: x })} />
        </Row>
        <Row title="Internet" desc="Let commands use the internet and open any page without asking. Searching the web, and reading what a search found, always works.">
          <Switch on={v.allowNetwork} onChange={(x) => s.update({ allowNetwork: x })} />
        </Row>
        <Row title="Browser" desc="Let the agent use sites in a browser window of its own: compare, fill in forms, shop. It asks once for each site, and always before it orders or pays. What you sign in to there stays signed in.">
          <Switch on={v.browser} onChange={(x) => s.update({ browser: x })} />
        </Row>
        <Row title="Computer use" desc="Offer a tool that takes screenshots and uses the mouse and keyboard on this desktop, outside the sandbox. A Mac asks you to allow it; on Linux it works with X11, Sway and Hyprland.">
          <Switch on={v.computerUse} onChange={(x) => s.update({ computerUse: x })} />
        </Row>
        <Row title="Images for every model" desc="Offer the image viewer even when the model's name does not say it reads images.">
          <Switch on={v.vision} onChange={(x) => s.update({ vision: x })} />
        </Row>
        <Row title="Undo for file changes" desc="Keep a copy of the files before each turn changes them, so you can put them back.">
          <Switch on={v.checkpoints} onChange={(x) => s.update({ checkpoints: x })} />
        </Row>
      </Section>
      {s.projects.length > 0 && (
        <Section title="Trusted folders" lead="In a trusted folder the agent may run commands, such as tests and builds, and load the project's hooks, plugins and connectors.">
          {s.projects.map((p) => (
            <Row key={p.path} title={p.name} desc={p.path}>
              <Switch on={p.trusted === true} onChange={(x) => void s.setTrust(p.path, x)} />
            </Row>
          ))}
        </Section>
      )}
      <ToolRules />
      <Section title="Rules from settings files" action={<button className="icon-btn sm" title="Read again" onClick={rules.reload}><Icon.Retry size={13} /></button>}>
        {!rules.data ? <Loading error={rules.error} /> : rules.data.rules.length === 0 ? (
          <Row title="No rules" desc="Add allow, ask and deny lists under permissions in settings.json below." />
        ) : (
          rules.data.rules.map((r, i) => (
            <div className="list-item" key={i}>
              <div className="lbl">
                <b><span className="tag">{String(r.decision ?? '')}</span> {String(r.rule ?? r.entry ?? JSON.stringify(r))}</b>
                {r.source && <code>{String(r.source)}</code>}
              </div>
            </div>
          ))
        )}
      </Section>
      {s.home && (
        <JsonFile
          path={joinPath(s.home, '.ramharness', 'settings.json')}
          title="Your settings.json"
          desc="Permissions, hooks, outputStyle and statusLine for every project. Projects can add their own .ramharness/settings.json."
          template={JSON.stringify({ permissions: { allow: ['Read', 'Bash(git status:*)'], ask: [], deny: ['Bash(rm -rf:*)'], defaultMode: 'default' } }, null, 2)}
        />
      )}
    </Page>
  );
}
