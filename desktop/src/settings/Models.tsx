// The default model and how it answers.
import { joinPath } from '../lib/bridge';
import { useStore } from '../lib/store';
import { Row } from '../components/common';
import { ModelPicker } from '../components/ModelPicker';
import { ModelTuning } from '../components/ModelTuning';
import { modelName, patched, providerName } from '../lib/models';
import * as Icon from '../components/icons';
import { Page, Section, useCli } from './parts';
import { JsonFile } from './Files';

function DefaultModel() {
  const s = useStore();
  const route = s.newChatRoute;
  return (
    <ModelPicker align="end" current={route} onPick={(r) => s.update({ defaultModel: r, lastModel: '' })}>
      {modelName(route)} <span className="d">{providerName(route)}</span>
      <Icon.ChevronDown size={13} />
    </ModelPicker>
  );
}

export function Models() {
  const s = useStore();
  const v = s.settings;
  const route = s.newChatRoute;
  const styles = useCli<{ selected: string; styles: { name: string; description: string; source: string }[] }>(['output-styles']);
  return (
    <Page title="Models" lead="Which model new chats use, and how the agent works with it.">
      <Section title="Default">
        <Row title="Model for new chats" desc="Follows the model you pick in a chat.">
          <DefaultModel />
        </Row>
        <Row title="Backup model" desc="Answers when the chat's model fails or has reached its limit.">
          {v.backupModel && (
            <button className="icon-btn sm" title="No backup model" onClick={() => s.update({ backupModel: '' })}>
              <Icon.X size={14} />
            </button>
          )}
          <ModelPicker align="end" current={v.backupModel} onPick={(r) => s.update({ backupModel: r })}>
            {v.backupModel ? <>{modelName(v.backupModel)} <span className="d">{providerName(v.backupModel)}</span></> : 'None'}
            <Icon.ChevronDown size={13} />
          </ModelPicker>
        </Row>
        <Row title="Agent profile" desc="Standard has file tools; minimal has one shell tool; chat has no tools.">
          <select className="select" value={v.profile} onChange={(e) => s.update({ profile: e.target.value as typeof v.profile })}>
            <option value="standard">Standard</option>
            <option value="minimal">Minimal</option>
            <option value="chat">Chat only</option>
          </select>
        </Row>
        <Row title="Context window" desc="Tokens the model takes. Older tool output is cleared near the limit. Default 128000.">
          <input className="input" inputMode="numeric" value={v.contextWindow} placeholder="128000" onChange={(e) => s.update({ contextWindow: e.target.value.replace(/\D/g, '') })} />
        </Row>
        <Row title="Output style" desc="How the agent writes its replies.">
          <select className="select" value={v.outputStyle} onChange={(e) => s.update({ outputStyle: e.target.value })}>
            <option value="">From settings ({styles.data?.selected ?? 'default'})</option>
            {styles.data?.styles.map((st) => (
              <option key={st.name} value={st.name}>{st.name} — {st.description}</option>
            ))}
          </select>
        </Row>
      </Section>
      <Section title={`How ${modelName(route)} answers`} lead="Each model keeps its own settings. A chat can change them from the model button in the message box.">
        <ModelTuning route={route} settings={v.tuning[route] ?? {}} onChange={(patch) => s.update({ tuning: { ...v.tuning, [route]: patched(v.tuning[route] ?? {}, patch) } })} />
      </Section>
      <Section title="Your models" lead="Starred models are in the short model menu. Star more of them in the window with all models.">
        {v.favoriteModels.map((m) => (
          <div key={m} className="list-item">
            <div className="lbl">
              <b>{modelName(m)}</b>
              <span>
                {providerName(m)}
                {s.readiness(m) === 'missing' ? ' · needs an API key' : ''} · <code>{m}</code>
              </span>
            </div>
            <button className="icon-btn sm" title="Remove" onClick={() => s.toggleFavorite(m)}>
              <Icon.X size={14} />
            </button>
          </div>
        ))}
        {!v.favoriteModels.length && <div className="empty-note">No starred models yet.</div>}
      </Section>
      {s.home && (
        <JsonFile
          path={joinPath(s.home, '.ramharness', 'routing.json')}
          title="Routing file"
          desc="Default route, fallbacks, a summarizer model and names for subagent models. The terminal reads the same file."
          template={JSON.stringify({ schema: 'ramharness.routing.v1', default: 'gemini:gemini-3.5-flash-lite', fallbacks: ['ollama:qwen3.5:4b'], models: { haiku: 'gemini:gemini-3.5-flash-lite' } }, null, 2)}
        />
      )}
    </Page>
  );
}
