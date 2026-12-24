// A Mermaid diagram in the house colours. The library is large, so it loads on first use.

import { useEffect, useState } from 'react';
import { useStore } from '../lib/store';

let serial = 0;

function token(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

async function draw(code: string, dark: boolean): Promise<string> {
  const { default: mermaid } = await import('mermaid');
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    theme: 'base',
    fontFamily: "'Inter Variable', sans-serif",
    flowchart: { htmlLabels: false, curve: 'linear' },
    themeVariables: {
      darkMode: dark,
      fontSize: '14px',
      background: token('--bg'),
      primaryColor: dark ? '#1f2c1b' : '#e3f0dc',
      primaryTextColor: token('--text'),
      primaryBorderColor: token('--accent-deep'),
      secondaryColor: dark ? '#17262e' : '#dcebf5',
      tertiaryColor: token('--raised'),
      lineColor: token('--muted'),
      textColor: token('--text'),
      edgeLabelBackground: token('--raised'),
      noteBkgColor: dark ? '#2b2818' : '#f7edc8',
      noteTextColor: token('--text'),
      noteBorderColor: token('--warn'),
    },
  });
  const id = `mermaid-${++serial}`;
  try {
    return (await mermaid.render(id, code)).svg;
  } finally {
    // A failed render leaves its scratch element in the page.
    document.getElementById(`d${id}`)?.remove();
  }
}

export default function Mermaid({ code }: { code: string }) {
  const { dark } = useStore();
  const [svg, setSvg] = useState('');
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true;
    draw(code, dark).then(
      (out) => live && (setSvg(out), setError('')),
      (e) => live && setError(String((e as Error).message ?? e)),
    );
    return () => {
      live = false;
    };
  }, [code, dark]);
  if (error) {
    return (
      <div className="genui-error">
        This diagram could not be drawn. <code>{error.split('\n')[0]}</code>
        <pre className="err-detail">{code}</pre>
      </div>
    );
  }
  if (!svg) return <div className="mermaid-view genui-loading">Drawing…</div>;
  return <div className="mermaid-view" dangerouslySetInnerHTML={{ __html: svg }} />;
}
