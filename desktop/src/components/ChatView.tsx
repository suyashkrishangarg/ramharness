import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { store, useStore } from '../lib/store';
import { Composer } from './Composer';
import { ApprovalCard, QuestionCard } from './Prompts';
import { pickProject } from './Sidebar';
import { Thread } from './Thread';
import * as Icon from './icons';
import { Scene } from './Scene';

const STARTERS = [
  { t: 'Explain this project', d: 'How it is laid out and where to start reading', p: 'Give me a tour of this project: what it does, how it is laid out, and where the main entry points are.' },
  { t: 'Find and fix a bug', d: 'Run the tests and fix what fails', p: 'Run the test suite, find what fails, and fix it. Tell me what you changed.' },
  { t: 'Review my changes', d: 'Look over the uncommitted diff', p: '/review' },
  { t: 'Write AGENTS.md', d: 'Instructions future sessions start from', p: '/init' },
];

function greeting(): string {
  const h = new Date().getHours();
  if (h < 5) return 'Working late';
  if (h < 12) return 'Good morning';
  if (h < 18) return 'Good afternoon';
  return 'Good evening';
}

export function ChatView() {
  const s = useStore();
  const chat = s.active();
  const scroller = useRef<HTMLDivElement>(null);
  const [stick, setStick] = useState(true);
  const [focusKey, setFocusKey] = useState(0);

  const items = chat?.transcript.items.length ?? 0;
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick) el.scrollTop = el.scrollHeight;
  });
  useEffect(() => setStick(true), [chat?.key]);
  // Charts, diagrams and pictures arrive after the text and push the end down.
  const thread = useRef<HTMLDivElement>(null);
  const stuck = useRef(true);
  const lastTop = useRef(0);
  stuck.current = stick;
  useEffect(() => {
    if (!thread.current) return;
    const watch = new ResizeObserver(() => {
      const el = scroller.current;
      if (el && stuck.current) el.scrollTop = el.scrollHeight;
    });
    watch.observe(thread.current);
    return () => watch.disconnect();
  }, [chat?.key, items === 0]);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const end = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    // Only a person scrolling up lets go of the end; a reply that grows faster than the scroll
    // event arrives does not.
    if (end) setStick(true);
    else if (el.scrollTop < lastTop.current - 1) setStick(false);
    lastTop.current = el.scrollTop;
  };

  if (!chat) return <div className="chat" />;
  const project = s.projects.find((p) => p.path === chat.project);
  const title = s.chatTitle(chat);
  const empty = items === 0 && !chat.optimistic && !chat.loading;
  const widthClass = s.settings.chatWidth === 'wide' ? 'wide' : s.settings.chatWidth === 'narrow' ? 'narrow' : '';

  const topbar = (
    <div className="topbar">
      {!s.sidebar && (
        <button className="icon-btn" title="New chat (Ctrl+N)" onClick={() => s.newChat()}>
          <Icon.Plus size={17} />
        </button>
      )}
      {project && <span className="crumb">{project.name}</span>}
      {project && title && <span className="crumb">/</span>}
      <span className="title">{title}</span>
      {chat.plan && <span className="pill strong"><Icon.Plan size={13} /> Plan mode</span>}
      {chat.busy && <span className="pill"><span className="dot busy" /> Working</span>}
      <span className="spacer" />
      {project && (
        <button className={`icon-btn ${s.rightPanel ? 'on' : ''}`} title="Artifacts, files, changes and tasks" onClick={() => s.togglePanel()}>
          <Icon.PanelRight size={16} />
        </button>
      )}
    </div>
  );

  if (!project) {
    return (
      <div className={`chat ${widthClass}`}>
        {topbar}
        <div className="hero">
          <div className="welcome">
            <Scene className="scene-welcome" />
            <h1 style={{ font: '600 30px/1.2 var(--display)', letterSpacing: '-0.03em', margin: 0 }}>Pick a folder to work in</h1>
            <p>ramharness reads, edits and runs code inside a project folder. Choose one to start a chat there.</p>
            <button className="btn primary" style={{ height: 40, padding: '0 20px' }} onClick={() => void pickProject()}>
              <Icon.Folder size={16} /> Open a project folder
            </button>
            {!s.exe && (
              <p style={{ fontSize: 13 }}>
                The ramharness engine was not found.{' '}
                <a href="#" onClick={(e) => { e.preventDefault(); s.openSettings('engine'); }}>Set its location</a>.
              </p>
            )}
          </div>
        </div>
      </div>
    );
  }

  const cards = (
    <>
      {project.trusted === undefined && <TrustCard path={project.path} name={project.name} />}
      {chat.approvals.map((a) => (
        <ApprovalCard key={a.id} chat={chat} a={a} />
      ))}
      {chat.questions.map((q) => (
        <QuestionCard key={q.id} chat={chat} q={q} />
      ))}
    </>
  );

  if (empty) {
    return (
      <div className={`chat ${widthClass}`}>
        {topbar}
        <div className="hero">
          <div className="hero-inner">
            <Scene />
            <h1>{greeting()}. What are we building?</h1>
            <p className="sub">in {project.name}</p>
            {cards}
            <Composer chat={chat} hero focusKey={focusKey} />
            <div className="starters">
              {STARTERS.map((st) => (
                <button key={st.t} className="starter" onClick={() => {
                    // Fill the box rather than send: one stray click should not start work.
                    chat.draft = st.p;
                    setFocusKey((k) => k + 1);
                    s.emit();
                  }}>
                  <b>{st.t}</b>
                  {st.d}
                </button>
              ))}
            </div>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className={`chat ${widthClass}`}>
      {topbar}
      <div className="scroll" ref={scroller} onScroll={onScroll}>
        <div className="thread" ref={thread}>
          {chat.loading && <div className="thinking"><span className="spin" /> Loading chat…</div>}
          <Thread
            chat={chat}
            onEdit={(text) => {
              chat.draft = text;
              setFocusKey((k) => k + 1);
              s.emit();
            }}
          />
        </div>
      </div>
      <div style={{ position: 'relative' }}>
        {!stick && (
          <div className="jump" style={{ bottom: 'calc(100% + 10px)' }}>
            <button
              className="btn sm"
              onClick={() => {
                const el = scroller.current;
                if (el) el.scrollTop = el.scrollHeight;
                setStick(true);
              }}
            >
              <Icon.ChevronDown size={14} /> Latest
            </button>
          </div>
        )}
      </div>
      <div style={{ padding: '0 24px' }}>{cards}</div>
      <Composer key={chat.key} chat={chat} focusKey={focusKey} />
    </div>
  );
}

/** Asks once per folder whether the agent may run commands there. */
function TrustCard({ path, name }: { path: string; name: string }) {
  return (
    <div className="ask-card trust-card" role="dialog" aria-label="Trust this folder">
      <div className="h">
        <Icon.Shield size={16} /> Do you trust the files in {name}?
      </div>
      <p className="hint-text">
        Trusting lets the agent run commands here, such as tests and builds, and load this project's hooks, plugins and
        connectors. Only trust folders whose contents you know. Without trust it can still read and edit files.
      </p>
      <div className="acts">
        <button className="btn primary" onClick={() => void store.setTrust(path, true)}>
          Trust this folder
        </button>
        <button className="btn" onClick={() => void store.setTrust(path, false)}>
          Not now
        </button>
        <span className="grow" />
        <span className="hint">Change it later in Settings → Permissions</span>
      </div>
    </div>
  );
}
