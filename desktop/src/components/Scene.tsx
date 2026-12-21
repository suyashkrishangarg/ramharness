// A small living pixel window above the empty states: the afternoon in the light
// theme, the dusk with fireflies in the dark one. It pauses when reduced motion is on
// or the window is hidden, and draws one still frame instead.

import { useEffect, useRef } from 'react';
import { CELL, DayScene, DuskScene } from '../lib/world';

export function Scene({ className = '' }: { className?: string }) {
  const ref = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const cv = ref.current;
    if (!cv) return;
    const root = document.documentElement;
    let scene: DayScene | DuskScene | null = null;
    let raf = 0;

    const still = () => root.classList.contains('reduce-motion') || matchMedia('(prefers-reduced-motion: reduce)').matches;
    const build = () => {
      scene = root.dataset.theme === 'dark' ? new DuskScene(cv) : new DayScene(cv);
      scene.resize();
      scene.draw(performance.now(), false);
    };
    const loop = (t: number) => {
      raf = requestAnimationFrame(loop);
      if (!document.hidden && !still()) scene?.draw(t, true);
    };
    build();
    raf = requestAnimationFrame(loop);

    const onMove = (e: PointerEvent) => {
      if (!scene) return;
      const r = cv.getBoundingClientRect();
      scene.pointer = { x: (e.clientX - r.left) / CELL, y: (e.clientY - r.top) / CELL };
    };
    const onEnter = () => { if (scene instanceof DuskScene) scene.gather = true; };
    const onLeave = () => { if (scene instanceof DuskScene) scene.gather = false; };
    cv.addEventListener('pointermove', onMove);
    cv.addEventListener('pointerenter', onEnter);
    cv.addEventListener('pointerleave', onLeave);
    const themeWatch = new MutationObserver(build);
    themeWatch.observe(root, { attributes: true, attributeFilter: ['data-theme'] });
    const ro = new ResizeObserver(() => { scene?.resize(); scene?.draw(performance.now(), false); });
    ro.observe(cv);

    return () => {
      cancelAnimationFrame(raf);
      cv.removeEventListener('pointermove', onMove);
      cv.removeEventListener('pointerenter', onEnter);
      cv.removeEventListener('pointerleave', onLeave);
      themeWatch.disconnect();
      ro.disconnect();
    };
  }, []);

  return (
    <div className={`scene ${className}`} aria-hidden="true">
      <canvas ref={ref} />
    </div>
  );
}
