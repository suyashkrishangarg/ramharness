// The engine this app starts, and its limits.
import { useEffect, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { native } from '../lib/bridge';
import { useStore } from '../lib/store';
import { Row, Switch } from '../components/common';
import { Page, Section } from './parts';

export function Engine() {
  const s = useStore();
  const v = s.settings;
  const [version, setVersion] = useState('');
  const [doctor, setDoctor] = useState('');
  const [envText, setEnvText] = useState(Object.entries(v.env).filter(([, x]) => x).map(([k, x]) => `${k}=${x}`).join('\n'));
  useEffect(() => {
    if (!s.exe) return;
    void native.cli(s.exe, ['version'], undefined, {}).then((o) => setVersion(o.stdout.trim() || o.stderr.trim()));
  }, [s.exe]);
  return (
    <Page title="Engine" lead="The app runs the ramharness engine in the background, one per open project.">
      <Section title="Location">
        <Row title="ramharness executable" desc={s.exe ? <>Using <code className="path">{s.exe}</code>{version && <> · {version.split('\n')[0]}</>}</> : 'Not found. Install ramharness or choose the file.'}>
          <input className="input" placeholder="detect automatically" value={v.enginePath} onChange={(e) => s.update({ enginePath: e.target.value })} />
          <button className="btn sm" onClick={async () => {
            const f = (await openDialog({ title: 'ramharness executable', filters: [{ name: 'Program', extensions: ['exe', ''] }] })) as string | null;
            if (f) s.update({ enginePath: f });
          }}>Browse</button>
        </Row>
        <Row title="Restart engines" desc="Applies changed settings now. Running turns are not interrupted.">
          <button className="btn sm" onClick={() => void s.restartIdleEngines().then(() => { if (s.activeProject) void s.ensureEngine(s.activeProject).catch(() => undefined); })}>Restart</button>
        </Row>
      </Section>
      <Section title="Behaviour">
        <Row title="Step budget" desc="Most model calls in one turn. Empty uses the profile's budget.">
          <input className="input" inputMode="numeric" value={v.maxSteps} placeholder="profile default" onChange={(e) => s.update({ maxSteps: e.target.value.replace(/\D/g, '') })} />
        </Row>
        <Row title="Agent teams" desc="Let the agent start teammates that work in parallel (experimental).">
          <Switch on={v.agentTeams} onChange={(x) => s.update({ agentTeams: x })} />
        </Row>
      </Section>
      <Section title="Environment">
        <Row stack title="Extra variables for the engine" desc="One KEY=value per line. Keys belong under Providers, not here.">
          <textarea className="textarea" rows={4} value={envText} onChange={(e) => setEnvText(e.target.value)} spellCheck={false} />
          <div className="save-bar">
            <button className="btn sm primary" onClick={() => {
              const env: Record<string, string> = {};
              for (const line of envText.split('\n')) {
                const i = line.indexOf('=');
                if (i > 0) env[line.slice(0, i).trim()] = line.slice(i + 1).trim();
              }
              s.update({ env });
              s.toast('Saved', 'ok');
            }}>Save</button>
          </div>
        </Row>
      </Section>
      <Section title="Diagnostics" action={<button className="btn sm" onClick={async () => {
        setDoctor('Running…');
        const o = await s.cli(['doctor']);
        setDoctor((o.stdout + o.stderr).trim());
      }}>Run doctor</button>}>
        {doctor ? <pre className="pre-out" style={{ border: 0, borderRadius: 16 }}>{doctor}</pre> : <Row title="Sandbox, shell and provider checks" desc="Run the doctor to see what works on this machine." />}
      </Section>
      {s.engineError && (
        <Section title="Last error"><pre className="pre-out" style={{ border: 0 }}>{s.engineError}</pre></Section>
      )}
    </Page>
  );
}
