// Look, keys to send, notifications and the tray.
import { useEffect, useState } from 'react';
import { native } from '../lib/bridge';
import { highlight } from '../lib/markdown';
import { keys, MAC } from '../lib/platform';
import { DEFAULTS } from '../lib/settings';
import { useStore } from '../lib/store';
import { Row, Switch, confirmAction } from '../components/common';
import * as Icon from '../components/icons';
import { Page, Section } from './parts';

const SAMPLE = highlight("const tea = pour('green', 2); // slowly", 'javascript');

/** The system keeps this one, so it is read from there. */
function StartAtLogin() {
  const s = useStore();
  const [on, setOn] = useState<boolean>();
  useEffect(() => void native.startsAtLogin().then(setOn, () => undefined), []);
  if (on === undefined) return null;
  const change = (x: boolean) => native.startAtLogin(x).then(() => setOn(x), (e) => s.toast(String(e), 'error'));
  return (
    <Row title="Start with the computer" desc="Opens quietly in the tray when you sign in, so scheduled tasks run.">
      <Switch on={on} label="Start with the computer" onChange={(x) => void change(x)} />
    </Row>
  );
}

export function General() {
  const s = useStore();
  const v = s.settings;
  return (
    <Page title="General" lead="How the app looks and behaves.">
      <Section title="Appearance">
        <Row title="Theme" desc="Follow the system, or choose.">
          <div className="seg">
            {(['system', 'light', 'dark'] as const).map((t) => (
              <button key={t} className={v.theme === t ? 'on' : ''} aria-pressed={v.theme === t} onClick={() => s.update({ theme: t })}>
                {t === 'system' ? 'System' : t === 'light' ? <><Icon.Sun size={14} /> Light</> : <><Icon.Moon size={14} /> Dark</>}
              </button>
            ))}
          </div>
        </Row>
        <Row title="Text size">
          <select className="select" value={v.fontSize} onChange={(e) => s.update({ fontSize: Number(e.target.value) })}>
            {[[13, 'Smallest'], [14, 'Small'], [15, 'Normal'], [16, 'Large'], [17, 'Largest']].map(([n, name]) => <option key={n} value={n}>{name}</option>)}
          </select>
        </Row>
        <Row title="Code font" desc="The name of a font installed on this computer. Empty uses the app's own.">
          <input className="input code-font" aria-label="Code font" value={v.codeFont} placeholder="Cascadia Code" spellCheck={false} onChange={(e) => s.update({ codeFont: e.target.value })} />
        </Row>
        <Row title="Code colours" desc={<code className="code-sample" aria-hidden="true" dangerouslySetInnerHTML={{ __html: SAMPLE }} />}>
          <div className="seg">
            {(['moss', 'classic', 'plain'] as const).map((c) => (
              <button key={c} className={v.codeTheme === c ? 'on' : ''} aria-pressed={v.codeTheme === c} onClick={() => s.update({ codeTheme: c })}>
                {c[0].toUpperCase() + c.slice(1)}
              </button>
            ))}
          </div>
        </Row>
        <Row title="Conversation width">
          <div className="seg">
            {(['narrow', 'normal', 'wide'] as const).map((w) => (
              <button key={w} className={v.chatWidth === w ? 'on' : ''} aria-pressed={v.chatWidth === w} onClick={() => s.update({ chatWidth: w })}>
                {w[0].toUpperCase() + w.slice(1)}
              </button>
            ))}
          </div>
        </Row>
        <Row title="Reduce motion" desc="Turn off animations.">
          <Switch on={v.reduceMotion} onChange={(x) => s.update({ reduceMotion: x })} />
        </Row>
      </Section>
      <Section title="Chat">
        <Row title="Send with" desc="The other combination adds a new line.">
          <div className="seg">
            <button className={v.sendKey === 'enter' ? 'on' : ''} aria-pressed={v.sendKey === 'enter'} onClick={() => s.update({ sendKey: 'enter' })}>Enter</button>
            <button className={v.sendKey === 'ctrl-enter' ? 'on' : ''} aria-pressed={v.sendKey === 'ctrl-enter'} onClick={() => s.update({ sendKey: 'ctrl-enter' })}>{keys('Ctrl+Enter')}</button>
          </div>
        </Row>
        <Row title="Charts and forms in replies" desc="Let the agent answer with charts, tables, choices and forms where they help.">
          <Switch on={v.generativeUi} onChange={(x) => s.update({ generativeUi: x })} />
        </Row>
        <Row title="Steps in a chat" desc="What you see of the agent's work once it is done. While it works you see the last steps.">
          <select className="select" value={v.steps} onChange={(e) => s.update({ steps: e.target.value as typeof v.steps })}>
            <option value="summary">One line</option>
            <option value="list">Every step</option>
            <option value="details">Every step, with its output</option>
          </select>
        </Row>
        <Row title="Show time and tokens" desc="Under each answer.">
          <Switch on={v.showTurnStats} onChange={(x) => s.update({ showTurnStats: x })} />
        </Row>
        <Row title="Name chats for me" desc="Asks the model for a short name after the first reply.">
          <Switch on={v.nameChats} onChange={(x) => s.update({ nameChats: x })} />
        </Row>
        <Row title="Archive old chats" desc="Moves a chat out of the list when nobody has written in it for this long. Pinned chats stay.">
          <select className="select" value={v.archiveAfter} onChange={(e) => { s.update({ archiveAfter: Number(e.target.value) }); void s.refreshSessions(); }}>
            {[[0, 'Never'], [7, 'After 7 days'], [30, 'After 30 days'], [90, 'After 90 days']].map(([n, name]) => <option key={n} value={n}>{name}</option>)}
          </select>
        </Row>
      </Section>
      <Section title="Notifications" lead="While another app is in front.">
        <Row title="When it finishes">
          <Switch on={v.notifyOnDone} label="Notify when it finishes" onChange={(x) => s.update({ notifyOnDone: x })} />
        </Row>
        <Row title="When it needs you" desc="A permission to give, or a question to answer.">
          <Switch on={v.notifyOnAsk} label="Notify when it needs you" onChange={(x) => s.update({ notifyOnAsk: x })} />
        </Row>
      </Section>
      <Section title="In the background">
        <StartAtLogin />
        <Row title="Keep the computer awake" desc="While a reply is running. The screen can still turn off.">
          <Switch on={v.keepAwake} label="Keep the computer awake" onChange={(x) => s.update({ keepAwake: x })} />
        </Row>
        {/* A Mac app always stays open when its window closes. */}
        {!MAC && (
          <Row title="Keep running in the tray" desc="Closing the window hides it, and scheduled tasks still run. Quit from the tray icon.">
            <Switch on={v.stayInTray} onChange={(x) => s.update({ stayInTray: x })} />
          </Row>
        )}
        <Row title="Quick question" desc={`${keys(v.quickKeys || DEFAULTS.quickKeys)} opens a small box from any app. What you ask starts a chat.`}>
          <Switch on={!!v.quickKeys} onChange={(x) => s.update({ quickKeys: x ? DEFAULTS.quickKeys : '' })} />
        </Row>
      </Section>
      <Section title="Reset">
        <Row title="Restore default settings" desc="API keys, projects and chats are kept.">
          <button className="btn sm" onClick={() => void confirmAction('Restore every setting to its default?', 'Reset', true).then((ok) => ok && s.update({ ...DEFAULTS, enginePath: v.enginePath }))}>
            Restore
          </button>
        </Row>
      </Section>
    </Page>
  );
}
