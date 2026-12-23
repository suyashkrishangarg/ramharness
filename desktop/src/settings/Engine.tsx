// The engine this app starts, and its limits.
import { useEffect, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { native } from '../lib/bridge';
import { useStore } from '../lib/store';
import { Row, Switch, copyText } from '../components/common';
import { modelName, providerName } from '../lib/models';
import { Page, Section, failure } from './parts';

/** What `ramharness doctor --json` says, as far as it is shown here. */
interface Report {
  engine: { version: string };
  host: { os: string; arch: string };
  paths: { root: string; root_writable: boolean; sessions_on_disk: number };
  provider: { name?: string; model?: string; configured: boolean; error?: string };
  sandbox: { selected?: string; confined: boolean; warnings?: string[] };
  shells: { tool: string; present: boolean }[];
}

const SHELLS: Record<string, string> = { bash: 'Bash', pwsh: 'PowerShell', cmd: 'Command Prompt', sh: 'sh' };

/** Whether what a reply needs is there, a row for each thing. */
function Health() {
  const s = useStore();
  const [report, setReport] = useState<Report | null>(null);
  const [said, setSaid] = useState('');
  const [busy, setBusy] = useState(false);
  const check = async () => {
    setBusy(true);
    setSaid('');
    try {
      const route = s.newChatRoute;
      const at = route.indexOf(':');
      const out = await s.cli(['doctor', '--json', ...(at > 0 ? ['--provider', route.slice(0, at), '--model', route.slice(at + 1)] : [])]);
      if (out.code !== 0) setSaid(failure(out));
      else setReport(JSON.parse(out.stdout) as Report);
    } catch (e) {
      setSaid(String(e));
    } finally {
      setBusy(false);
    }
  };
  const row = (title: string, ok: boolean, good: string, bad: string, desc: string) => (
    <Row title={title} desc={desc}><span className={`tag ${ok ? 'ok' : 'warn'}`}>{ok ? good : bad}</span></Row>
  );
  const r = report;
  const shells = r?.shells.filter((x) => x.present).map((x) => SHELLS[x.tool] ?? x.tool) ?? [];
  return (
    <Section title="Check" lead="Whether everything a reply needs is there." action={
      <span className="acts">
        {r && <button className="btn sm" onClick={() => void copyText(JSON.stringify(r, null, 2)).then(() => s.toast('Copied. It names your folders, but holds no keys.', 'ok'))}>Copy report</button>}
        <button className="btn sm" disabled={busy} onClick={() => void check()}>{busy ? 'Checking…' : r ? 'Check again' : 'Check now'}</button>
      </span>
    }>
      {said && <p className="server-said" role="alert">{said}</p>}
      {r && (
        <>
          {row('Model', r.provider.configured, 'Ready', 'Missing', r.provider.name && !r.provider.error ? `${r.provider.model ? modelName(`${r.provider.name}:${r.provider.model}`) : 'The usual model'} from ${providerName(r.provider.name)}${r.provider.configured ? '' : '. Its key is missing.'}` : 'No model is set up. Add one under Providers.')}
          {row('Sandbox', r.sandbox.confined, 'On', 'None', r.sandbox.confined ? 'Commands can only change the project, unless you choose full access.' : 'Commands run with your own rights on this computer.')}
          {row('Shells', shells.length > 0, 'Found', 'Missing', shells.length ? shells.join(', ') : 'The agent cannot run commands without one.')}
          {row('Chats', r.paths.root_writable, 'Kept', 'Not kept', r.paths.root_writable ? `${r.paths.sessions_on_disk} in ${r.paths.root}` : `Nothing can be written in ${r.paths.root}`)}
          {r.sandbox.warnings?.map((w) => <Row key={w} title="Note" desc={w} />)}
        </>
      )}
    </Section>
  );
}

export function Engine() {
  const s = useStore();
  const v = s.settings;
  const [version, setVersion] = useState('');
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
          <button className="btn sm" onClick={() => void s.renewEngines().then(() => { if (s.activeProject) void s.ensureEngine(s.activeProject).catch(() => undefined); })}>Restart</button>
        </Row>
      </Section>
      <Section title="Behaviour">
        <Row title="Step budget" desc="The most model calls one reply may take. Leave it empty for the usual limit.">
          <input className="input" inputMode="numeric" value={v.maxSteps} placeholder="usual limit" onChange={(e) => s.update({ maxSteps: e.target.value.replace(/\D/g, '') })} />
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
      <Health />
      {s.engineError && (
        <Section title="Last error"><pre className="pre-out" style={{ border: 0 }}>{s.engineError}</pre></Section>
      )}
    </Page>
  );
}
