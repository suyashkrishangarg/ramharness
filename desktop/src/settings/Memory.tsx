// What is remembered between chats.
import { joinPath } from '../lib/bridge';
import { useStore } from '../lib/store';
import { Row, Switch } from '../components/common';
import { Page, Section } from './parts';
import { TextFile } from './Files';

export function Memory() {
  const s = useStore();
  const v = s.settings;
  const p = s.activeProject;
  return (
    <Page title="Memory" lead="What the agent knows before you say anything. AGENTS.md (and CLAUDE.md) files are read from the project root down, then the project's memory file.">
      <Section title="Auto memory">
        <Row title="Let the agent keep notes" desc="It saves what it learns about a project with its memory tool, under ~/.ramharness/projects.">
          <Switch on={v.autoMemory} onChange={(x) => s.update({ autoMemory: x })} />
        </Row>
      </Section>
      {p ? (
        <>
          <TextFile path={joinPath(p, 'AGENTS.md')} title="Project instructions (AGENTS.md)" desc="Shared with everyone who works on the project. Commit it." />
          <TextFile path={joinPath(p, '.ramharness', 'memory.md')} title="Project memory (.ramharness/memory.md)" desc="Notes for this project on this machine." />
        </>
      ) : (
        <Section><Row title="Open a project" desc="Its instruction and memory files show here." /></Section>
      )}
      <Section title="Extra instructions for every chat">
        <Row stack title="Added to the system prompt" desc="Applies to chats this app starts.">
          <textarea className="textarea" rows={5} defaultValue={v.appendSystemPrompt} onBlur={(e) => s.update({ appendSystemPrompt: e.target.value })} placeholder="e.g. Reply in British English. Prefer small commits." />
        </Row>
      </Section>
    </Page>
  );
}
