// Using a ChatGPT plan: sign in once in the browser, and its models join the menu. The wording and
// the button follow OpenAI's guidelines (https://developers.openai.com/siwc/ui-ux-guidelines).

import { useCallback, useEffect, useRef, useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { MANAGE_USAGE, type PlanAccount } from '../lib/models';
import { store } from '../lib/store';
import { Row, confirmAction } from '../components/common';
import * as Icon from '../components/icons';
import { Section, failure } from './parts';

/** Set once the first sign-in was explained. */
const TOLD_KEY = 'ramharness.chatgpt.told';
export const PLAN_HINT = 'For ChatGPT Plus and Pro. Its models then show up in the model menu, with no key.';

const accountsNow = async () =>
  (await store.cliJson<{ accounts: PlanAccount[] }>(['chatgpt'], true).catch(() => ({ accounts: [] }))).accounts;

/** The sign-in row: OpenAI's button, what to do meanwhile, and what went wrong. */
export function SignIn({ title, desc, another = false, load = accountsNow }: { title: string; desc: string; another?: boolean; load?: () => Promise<PlanAccount[]> }) {
  const [waiting, setWaiting] = useState(false);
  const [said, setSaid] = useState('');
  const attempt = useRef(0);
  const signIn = async () => {
    // Pressed again, it opens the page again; only the last try counts.
    const mine = ++attempt.current;
    setWaiting(true);
    setSaid('');
    const out = await store.cli(['chatgpt', 'login', ...(another ? ['--new'] : [])]).catch((e) => ({ code: 1, stdout: '', stderr: String(e) }));
    const now = await load();
    const using = now.some((a) => a.active && a.signed_in && a.plan);
    if (mine !== attempt.current) return;
    setWaiting(false);
    // The engine writes the address first; the reason is the last line.
    if (out.code !== 0) return setSaid(failure(out).split('\n').filter(Boolean).pop() ?? '');
    void store.loadCatalog();
    if (!using) return setSaid('You are signed in, but did not allow the use of your plan. Continue with ChatGPT again to allow it, or use an API key.');
    if (localStorage.getItem(TOLD_KEY)) return store.toast('Signed in to ChatGPT', 'ok');
    localStorage.setItem(TOLD_KEY, '1');
    const gotIt = await confirmAction("You're using your ChatGPT plan: Chats with ChatGPT models use the plan's included usage or credits. You can see and limit that in ChatGPT's settings.", 'Got it', false, 'Manage usage');
    if (gotIt === false) void openUrl(MANAGE_USAGE);
  };
  return (
    <>
      <Row title={title} desc={waiting ? 'Finish in your browser; it may ask twice. Nothing opened? Press the button again.' : desc}>
        <button className="btn sm chatgpt" onClick={() => void signIn()}><Icon.ChatGpt size={16} /> Continue with ChatGPT</button>
      </Row>
      {said && <p className="server-said" role="alert">{said}</p>}
    </>
  );
}

export function ChatGpt() {
  const [accounts, setAccounts] = useState<PlanAccount[]>([]);
  const load = useCallback(async () => {
    const now = await accountsNow();
    setAccounts(now);
    return now;
  }, []);
  useEffect(() => void load(), [load]);

  const changed = async () => {
    await load();
    await store.loadCatalog();
  };
  const run = async (args: string[], ok: string) => {
    const out = await store.cli(['chatgpt', ...args]);
    if (out.code !== 0) store.toast(failure(out), 'error');
    // Signing out can succeed here and not be confirmed there.
    else store.toast(args[0] === 'logout' ? out.stdout.trim() || ok : ok, 'ok');
    await changed();
  };

  const here = accounts.filter((a) => a.signed_in);
  const named = (a: PlanAccount) => (here.filter((b) => b.email === a.email).length > 1 ? `${a.email} (${a.id.slice(-6)})` : a.email);
  return (
    <Section title="Your ChatGPT plan" lead="Use the plan you already pay for. The sign-in stays on this computer, and you can limit or end it in ChatGPT's settings.">
      {here.map((a) => (
        <Row key={a.id} title={<span>{named(a)} {a.active && (a.plan ? <span className="tag ok">Using ChatGPT plan</span> : <span className="tag warn">Plan not allowed</span>)}</span>} desc="Signed in to ChatGPT">
          {a.active ? (
            <>
              {a.plan && <button className="btn sm" onClick={() => void openUrl(MANAGE_USAGE)}>Manage usage</button>}
              <button className="btn sm danger" onClick={() => void run(['logout'], 'Signed out of ChatGPT')}>Sign out</button>
            </>
          ) : (
            <button className="btn sm" onClick={() => void run(['use', a.id], `Using the plan of ${a.email}`)}>Use this one</button>
          )}
        </Row>
      ))}
      {here.some((a) => a.active && !a.plan) && <SignIn title="Allow your plan" desc="ramharness may not use the plan of this account yet." load={load} />}
      {here.length ? (
        <SignIn title="Another account" desc="Or another workspace of the same account." another load={load} />
      ) : (
        <SignIn title="Use your ChatGPT plan" desc={PLAN_HINT} load={load} />
      )}
    </Section>
  );
}
