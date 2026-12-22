// What every settings page is made of.

import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react';
import { store } from '../lib/store';

/** Set where a page is shown under a title of its own. */
export const Titled = createContext(false);

export function Page({ title, lead, children }: { title: string; lead?: ReactNode; children: ReactNode }) {
  const titled = useContext(Titled);
  return (
    <>
      {!titled && <h3>{title}</h3>}
      {lead && <p className="lead">{lead}</p>}
      {children}
    </>
  );
}

export function Section({ title, children, action, lead }: { title?: string; children: ReactNode; action?: ReactNode; lead?: ReactNode }) {
  return (
    <div className="section">
      {(title || action) && (
        <div style={{ display: 'flex', alignItems: 'center', marginBottom: lead ? 2 : 8 }}>
          {title && <h4 style={{ flex: 1, margin: 0 }}>{title}</h4>}
          {action}
        </div>
      )}
      {lead && <p className="section-lead">{lead}</p>}
      <div className="card">{children}</div>
    </div>
  );
}

export function useCli<T>(args: string[], deps: unknown[] = [], anywhere = false) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [n, setN] = useState(0);
  useEffect(() => {
    let live = true;
    setError(null);
    store
      .cliJson<T>(args, anywhere)
      .then((d) => live && setData(d))
      .catch((e) => live && setError(String(e.message ?? e)));
    return () => {
      live = false;
    };
  }, [n, store.activeProject, ...deps]);
  return { data, error, reload: useCallback(() => setN((x) => x + 1), []) };
}

export function Loading({ error }: { error: string | null }) {
  return <div className="row"><div className="lbl"><span>{error ? `Could not load: ${error}` : 'Loading…'}</span></div></div>;
}

/** Why an engine command failed. */
export const failure = (out: { stderr: string; stdout: string }) => (out.stderr.trim() || out.stdout.trim()).replace(/^ramharness:\s*/, '') || 'It did not work';
