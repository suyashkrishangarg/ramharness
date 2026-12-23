// The user's own shell beside the chat. A terminal belongs to its folder and keeps running while
// the panel shows something else.

import { useEffect, useRef, useState } from 'react';
import { FitAddon } from '@xterm/addon-fit';
import { Terminal as Screen } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { isMod } from '../lib/platform';
import { native, onTermData, onTermExit } from '../lib/bridge';
import { type Chat, store, useStore } from '../lib/store';
import * as Icon from './icons';

interface Session {
  screen: Screen;
  fit: FitAddon;
  box: HTMLDivElement;
  id: number | null;
  ended: boolean;
}

const sessions = new Map<string, Session>();
/** What a terminal printed before its number came back. */
const early = new Map<number, string>();
const byId = (id: number) => [...sessions.values()].find((t) => t.id === id);

let listening = false;
function listen(): void {
  if (listening) return;
  listening = true;
  void onTermData((id, text) => {
    const t = byId(id);
    if (t) t.screen.write(text);
    else early.set(id, (early.get(id) ?? '') + text);
  });
  void onTermExit((id) => {
    const t = byId(id);
    if (!t) return;
    t.ended = true;
    t.screen.write('\r\n\x1b[2mThe shell ended. Press Enter for a new one.\x1b[0m');
  });
}

function colors() {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return {
    background: v('--bg'), foreground: v('--text'), cursor: v('--accent'), cursorAccent: v('--bg'),
    selectionBackground: v('--line-strong'), black: v('--faint'), brightBlack: v('--muted'), white: v('--text'), brightWhite: v('--text'),
    red: v('--del'), brightRed: v('--del'), green: v('--add'), brightGreen: v('--add'), yellow: v('--warn'), brightYellow: v('--warn'),
    blue: v('--sea-text'), brightBlue: v('--sea-text'), cyan: v('--sea-text'), brightCyan: v('--sea-text'), magenta: v('--accent-text'), brightMagenta: v('--accent-text'),
  };
}

async function start(folder: string, t: Session): Promise<void> {
  t.ended = false;
  try {
    await store.makeFolder(folder);
    t.id = await native.termOpen(folder, t.screen.cols, t.screen.rows);
    t.screen.write(early.get(t.id) ?? '');
    early.delete(t.id);
  } catch (e) {
    t.ended = true;
    t.screen.write(`${e}\r\nPress Enter to try again.`);
  }
}

function open(folder: string): Session {
  const known = sessions.get(folder);
  if (known) return known;
  listen();
  const box = document.createElement('div');
  box.className = 'term-screen';
  const css = getComputedStyle(document.documentElement);
  const screen = new Screen({ fontFamily: css.getPropertyValue('--mono'), fontSize: 13, lineHeight: 1.25, cursorBlink: false, scrollback: 5000, theme: colors() });
  const fit = new FitAddon();
  screen.loadAddon(fit);
  const t: Session = { screen, fit, box, id: null, ended: false };
  sessions.set(folder, t);
  screen.onData((text) => {
    if (!t.ended) {
      if (t.id !== null) void native.termWrite(t.id, text).catch(() => undefined);
    } else if (text === '\r') {
      if (t.id !== null) void native.termClose(t.id);
      screen.reset();
      void start(folder, t);
    }
  });
  screen.onResize(({ cols, rows }) => {
    if (t.id !== null) void native.termResize(t.id, cols, rows).catch(() => undefined);
  });
  // Copy with Ctrl+C (Command+C on a Mac) only while something is selected; the app's own keys go to the app.
  screen.attachCustomKeyEventHandler((e) => {
    const mod = isMod(e);
    if (mod && e.key === 'c' && screen.hasSelection()) {
      if (e.type === 'keydown') void navigator.clipboard.writeText(screen.getSelection());
      return false;
    }
    if (mod && e.key === 'v') return false;
    return !(mod && (e.key === '`' || e.key === 'j'));
  });
  return t;
}

export function TerminalPane({ chat }: { chat: Chat }) {
  const s = useStore();
  const holder = useRef<HTMLDivElement>(null);
  const [selected, setSelected] = useState('');
  const folder = chat.project;
  useEffect(() => {
    const t = open(folder);
    holder.current!.append(t.box);
    if (!t.screen.element) t.screen.open(t.box);
    const refit = () => holder.current?.clientHeight && t.fit.fit();
    refit();
    if (t.id === null) void start(folder, t);
    t.screen.focus();
    const watch = new ResizeObserver(refit);
    watch.observe(holder.current!);
    const picked = t.screen.onSelectionChange(() => setSelected(t.screen.getSelection()));
    return () => {
      watch.disconnect();
      picked.dispose();
      t.box.remove();
    };
  }, [folder]);
  useEffect(() => {
    const fontFamily = getComputedStyle(document.documentElement).getPropertyValue('--mono');
    for (const t of sessions.values()) Object.assign(t.screen.options, { theme: colors(), fontFamily });
  }, [s.dark, s.settings.codeFont]);
  return (
    <div className="term">
      <div className="term-holder" ref={holder} />
      {selected.trim() && (
        <button
          className="btn sm"
          onClick={() => {
            chat.attach = { name: 'terminal.txt', text: selected };
            s.emit();
          }}
        >
          <Icon.Paperclip size={13} /> Add to message
        </button>
      )}
    </div>
  );
}
