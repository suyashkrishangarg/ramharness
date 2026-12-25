import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { type Chat, store, useStore } from '../lib/store';
import { Topbar } from './Chrome';
import { Composer } from './Composer';
import { Find } from './Find';
import { Menu } from './Menu';
import { ApprovalCard, QuestionCard } from './Prompts';
import { Scene } from './Scene';
import { Setup } from './Setup';
import { ChatTitle } from './Sidebar';
import { blockedByTrust, blockedOffline } from '../lib/transcript';
import { Thread } from './Thread';
import { chatEntries } from './chat-actions';
import * as Icon from './icons';

const STARTERS = [
  { icon: Icon.Book, label: 'Explain this project', prompt: 'Give me a tour of this project: what it does, how it is laid out, and where the main entry points are.' },
  { icon: Icon.Tasks, label: 'Fix failing tests', prompt: 'Run the test suite, find what fails, and fix it. Tell me what you changed.' },
  { icon: Icon.Eye, label: 'Review my changes', prompt: '/review' },
];
/** For a chat without a folder. */
const LOOSE_STARTERS = [
  { icon: Icon.Window, label: 'Make a page or tool', prompt: 'Make a small web page I can keep: ' },
  { icon: Icon.Flow, label: 'Draw a diagram', prompt: 'Draw a diagram of ' },
  { icon: Icon.File, label: 'Write a document', prompt: 'Help me write ' },
];

function greeting(): string {
  const h = new Date().getHours();
  if (h < 5) return 'Working late?';
  if (h < 12) return 'Good morning';
  if (h < 18) return 'Good afternoon';
  return 'Good evening';
}

function ChatBar({ chat }: { chat: Chat }) {
  const s = useStore();
  const [editing, setEditing] = useState(false);
  const title = s.chatTitle(chat);
  const id = chat.sessionId;
  const project = s.projectAt(chat.project);
  useEffect(() => setEditing(false), [chat.key]);
  return (
    <Topbar>
      {id && title ? (
        <>
          {project && <span className="crumb">{project.name}{project.path !== chat.project && ' (worktree)'}<span className="slash">/</span></span>}
          <h1 className="sr-only">{title}</h1>
          {editing ? (
            <span className="title editing"><ChatTitle id={id} title={title} editing onDone={() => setEditing(false)} /></span>
          ) : (
            <Menu className="title" title="Rename, archive and more" width={240} items={() => chatEntries(id, () => setEditing(true), chat)}>
              <span>{title}</span>
              <Icon.ChevronDown size={14} />
            </Menu>
          )}
        </>
      ) : (
        <span className="crumb">{chat.temporary ? 'Temporary chat' : ''}</span>
      )}
      {id && title && chat.temporary && <span className="tag" title="It is deleted when you open another chat">Temporary</span>}
      <span className="spacer" data-tauri-drag-region />
      {!id && !chat.busy && (
        <button
          className={`icon-btn ${chat.temporary ? 'on' : ''}`}
          title={chat.temporary ? 'Keep this chat' : 'Temporary chat: not listed, and deleted when you open another one'}
          aria-pressed={chat.temporary}
          onClick={() => {
            chat.temporary = !chat.temporary;
            s.emit();
          }}
        >
          <Icon.Hourglass size={17} />
        </button>
      )}
      {chat.project && !s.rightPanel && (
        <button className="icon-btn" title={s.tip('Files, changes and artifacts', 'panel')} onClick={() => s.togglePanel()}>
          <Icon.PanelRight size={17} />
        </button>
      )}
    </Topbar>
  );
}

/** Follows the end of the thread until the reader scrolls up, and again once they come back. */
function useStickToEnd(chat: Chat | undefined, empty: boolean) {
  const scroller = useRef<HTMLDivElement>(null);
  const thread = useRef<HTMLDivElement>(null);
  const [stick, setStick] = useState(true);
  const stuck = useRef(true);
  const lastTop = useRef(0);
  stuck.current = stick;
  const toEnd = () => {
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
  };
  useLayoutEffect(() => {
    if (stick) toEnd();
  });
  useEffect(() => setStick(true), [chat?.key]);
  // Charts, diagrams and pictures arrive after the text and push the end down.
  useEffect(() => {
    if (!thread.current) return;
    const watch = new ResizeObserver(() => stuck.current && toEnd());
    watch.observe(thread.current);
    return () => watch.disconnect();
  }, [chat?.key, empty]);
  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    // Only a person scrolling up lets go of the end; a reply that grows faster than the scroll
    // event arrives does not.
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 80) setStick(true);
    else if (el.scrollTop < lastTop.current - 1) setStick(false);
    lastTop.current = el.scrollTop;
  };
  return {
    scroller,
    thread,
    stick,
    onScroll,
    latest: () => {
      toEnd();
      setStick(true);
    },
  };
}

export function ChatView() {
  const s = useStore();
  const chat = s.active();
  const [focusKey, setFocusKey] = useState(0);
  const empty = !!chat && chat.transcript.items.length === 0 && !chat.optimistic && !chat.loading;
  const { scroller, thread, stick, onScroll, latest } = useStickToEnd(chat, empty);
  if (!chat) return <div className="chat" />;

  // Fills the box rather than sends: one stray click should not start work.
  const fill = (text: string) => {
    chat.draft = text;
    setFocusKey((k) => k + 1);
    s.emit();
  };
  const project = s.projectAt(chat.project);
  const blocked = project?.trusted === false && !chat.busy ? blockedByTrust(chat.transcript.items) : null;
  const offline = !s.settings.allowNetwork && !chat.busy && !blocked ? blockedOffline(chat.transcript.items) : null;
  const cards = (
    <div className="cards">
      {!s.exe && <EngineCard />}
      {project && project.trusted === undefined && <TrustCard path={project.path} name={project.name} />}
      {project && blocked && s.cardLeft !== chat.key + blocked && <BlockedCard chat={chat} path={project.path} name={project.name} call={blocked} />}
      {offline && s.cardLeft !== chat.key + offline && <OfflineCard chat={chat} call={offline} />}
      {chat.approvals.map((a) => <ApprovalCard key={a.id} chat={chat} a={a} />)}
      {chat.questions.map((q) => <QuestionCard key={q.id} chat={chat} q={q} />)}
    </div>
  );
  const last = s.sessions.find((r) => {
    const meta = s.meta[r.session_id];
    return meta?.project === chat.project && meta.title && !meta.archived;
  });

  return (
    <div className={`chat ${s.settings.chatWidth}`}>
      <ChatBar chat={chat} />
      {s.findOpen && !empty && <Find key={chat.key} thread={thread} version={chat.transcript.items.length} onClose={() => s.setFind(false)} />}
      {empty ? (
        <div className="hero">
          <div className="hero-inner">
            <h1>{chat.temporary ? 'Just for now' : greeting()}</h1>
            {chat.temporary && <p className="lead">This chat stays out of the list and is deleted when you open another one. Files it changes stay changed.</p>}
            {cards}
            <Composer chat={chat} hero focusKey={focusKey} />
            {!chat.model && !s.defaultRoute ? <Setup /> : <div className="starters">
              {last && (
                <button className="last" title="Go back to your last chat" onClick={() => void s.openSession(last.session_id)}>
                  <Icon.Clock size={15} /> <span>Back to “{s.titleFor(last.session_id)}”</span>
                </button>
              )}
              {(project ? STARTERS : LOOSE_STARTERS).slice(0, last ? 2 : 3).map((st) => (
                <button key={st.label} onClick={() => fill(st.prompt)}>
                  <st.icon size={15} /> <span>{st.label}</span>
                </button>
              ))}
            </div>}
          </div>
          <Scene />
        </div>
      ) : (
        <>
          <div className="scroll" ref={scroller} onScroll={onScroll}>
            <div className="thread" ref={thread}>
              {chat.loading && <div className="thinking"><span className="spin" /> Loading chat…</div>}
              <Thread chat={chat} />
            </div>
          </div>
          <div className="dock">
            {!stick && (
              <button className="jump" title="Go to the latest" onClick={latest}><Icon.ChevronDown size={17} /></button>
            )}
            {cards}
            <Composer key={chat.key} chat={chat} focusKey={focusKey} />
          </div>
        </>
      )}
    </div>
  );
}

function EngineCard() {
  return (
    <div className="ask-card" role="alert">
      <div className="h">The ramharness engine was not found</div>
      <p>The app needs it to talk to models and work on files. It comes with the installer.</p>
      <div className="acts">
        <button className="btn primary" onClick={() => store.openSettings('engine')}>Set its location</button>
      </div>
    </div>
  );
}

/** After "Not now", says why commands failed, and offers the way out. */
function BlockedCard({ chat, path, name, call }: { chat: Chat; path: string; name: string; call: string }) {
  const go = async () => {
    if (await store.setTrust(path, true)) await store.send(chat, 'I trust this folder now, so commands can run. Please continue.');
  };
  return (
    <div className="ask-card" role="alert">
      <div className="h">Commands are off in {name}</div>
      <p>You have not trusted this folder, so the agent could not run anything in it. It can still read and edit files.</p>
      <div className="acts">
        <button className="btn primary" onClick={() => void go()}>Trust and continue</button>
        <button className="btn" onClick={() => store.leaveCard(chat.key + call)}>Leave it off</button>
      </div>
    </div>
  );
}

/** Says that a command had no internet, and turns it on right there. */
function OfflineCard({ chat, call }: { chat: Chat; call: string }) {
  const go = async () => {
    await store.allowInternet();
    await store.send(chat, 'Commands can use the internet now. Please continue.');
  };
  return (
    <div className="ask-card" role="alert">
      <div className="h">A command needed the internet</div>
      <p>The sandbox keeps commands offline, so nothing could be downloaded or installed. Allowing it applies to all chats; you can turn it off in Settings, under Permissions.</p>
      <div className="acts">
        <button className="btn primary" onClick={() => void go()}>Allow and continue</button>
        <button className="btn" onClick={() => store.leaveCard(chat.key + call)}>Stay offline</button>
      </div>
    </div>
  );
}

/** Asks once per folder whether the agent may run commands there. */
function TrustCard({ path, name }: { path: string; name: string }) {
  return (
    <div className="ask-card" role="dialog" aria-label="Trust this folder">
      <div className="h">Do you trust the files in {name}?</div>
      <p>
        Trusting lets the agent run commands here, such as tests and builds, and load this folder's hooks, plugins and
        connectors. Without trust it can still read and edit files. You can change this in Settings.
      </p>
      <div className="acts">
        <button className="btn primary" onClick={() => void store.setTrust(path, true)}>Trust this folder</button>
        <button className="btn" onClick={() => void store.setTrust(path, false)}>Not now</button>
      </div>
    </div>
  );
}
