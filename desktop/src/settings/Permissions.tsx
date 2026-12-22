// What the agent may do, and the settings files behind it.
import { joinPath } from '../lib/bridge';
import { type PermissionMode } from '../lib/settings';
import { useStore } from '../lib/store';
import { Row, Switch } from '../components/common';
import { MODES } from '../components/Composer';
import * as Icon from '../components/icons';
import { Loading, Page, Section, useCli } from './parts';
import { JsonFile } from './Files';

export function Permissions() {
  const s = useStore();
  const v = s.settings;
  const rules = useCli<{ rules: { decision?: string; rule?: string; source?: string; entry?: string }[]; notes: string[] }>(['permissions']);
  return (
    <Page title="Permissions" lead="What the agent may do without asking. Each chat can change its mode from the composer.">
      {s.projects.length > 0 && (
        <Section title="Trusted folders" lead="In a trusted folder the agent may run commands, such as tests and builds, and load the project's hooks, plugins and connectors.">
          {s.projects.map((p) => (
            <Row key={p.path} title={p.name} desc={p.path}>
              <Switch on={p.trusted === true} onChange={(x) => void s.setTrust(p.path, x)} />
            </Row>
          ))}
        </Section>
      )}
      <Section title="New chats">
        <Row title="Mode" desc={MODES.find((m) => m.id === v.permissionMode)?.desc}>
          <select className="select" value={v.permissionMode} onChange={(e) => s.update({ permissionMode: e.target.value as PermissionMode })}>
            {MODES.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
          </select>
        </Row>
        <Row title="Plan first" desc="New chats start in plan mode: read, then propose.">
          <Switch on={v.planByDefault} onChange={(x) => s.update({ planByDefault: x })} />
        </Row>
        <Row title="Network" desc="Let commands, web fetch and web search use the internet.">
          <Switch on={v.allowNetwork} onChange={(x) => s.update({ allowNetwork: x })} />
        </Row>
        <Row title="Computer use" desc="Offer a tool that takes screenshots and uses the mouse and keyboard on this desktop, outside the sandbox.">
          <Switch on={v.computerUse} onChange={(x) => s.update({ computerUse: x })} />
        </Row>
        <Row title="Browser" desc="Offer a tool that drives the ego lite browser on this computer, outside the sandbox. Needs ego lite installed and the network on.">
          <Switch on={v.browser} onChange={(x) => s.update({ browser: x })} />
        </Row>
        <Row title="Images for every model" desc="Offer the image viewer even when the model's name does not say it reads images.">
          <Switch on={v.vision} onChange={(x) => s.update({ vision: x })} />
        </Row>
        <Row title="Checkpoints" desc="Snapshot files before each turn changes them, so a turn can be undone.">
          <Switch on={v.checkpoints} onChange={(x) => s.update({ checkpoints: x })} />
        </Row>
      </Section>
      <Section title="Tool rules for this app">
        <Row title="Always allow" desc={<>Claude Code's form, separated by commas: <code>Bash(git log:*), Read</code></>}>
          <input className="input" defaultValue={v.allowedTools} onBlur={(e) => s.update({ allowedTools: e.target.value })} />
        </Row>
        <Row title="Never allow" desc={<>A bare name removes the tool: <code>web_fetch, Bash(rm:*)</code></>}>
          <input className="input" defaultValue={v.disallowedTools} onBlur={(e) => s.update({ disallowedTools: e.target.value })} />
        </Row>
      </Section>
      <Section title="Rules from settings files" action={<button className="btn sm ghost" onClick={rules.reload}><Icon.Retry size={13} /></button>}>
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
