/* The pixel worlds behind the empty states, shared with ramyaai.tech: a summer afternoon
   (light theme) and a dusk with fireflies (dark theme), drawn at a quarter of the screen
   resolution and scaled up with crisp pixels. */
const MARK = [
  ".......###..........",
  "......######........",
  "......#######.......",
  ".....#######........",
  "...#########........",
  "..##########...####.",
  "..##################",
  "..#################.",
  ".....#############..",
  "....############....",
  "...###########......",
  "...#########........",
  "..########..........",
  ".########...........",
  ".########...........",
  "#########...........",
  "########............",
  ".#######............",
  ".#######............",
  "..#####.............",
  "...####.............",
  "....###.............",
];

export const CELL = 4;
const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
const mk = (w: number, h: number) => {
  const c = document.createElement("canvas");
  c.width = Math.max(1, w);
  c.height = Math.max(1, h);
  return c;
};
const ctx2d = (c: HTMLCanvasElement) => c.getContext("2d") as CanvasRenderingContext2D;

/** a dithered vertical gradient between bands of colour, the way 16-colour games drew skies */
function ditherBands(g: CanvasRenderingContext2D, x0: number, y0: number, w: number, h: number, cols: string[]) {
  for (let y = 0; y < h; y++) {
    const t = (y / Math.max(1, h - 1)) * (cols.length - 1);
    const i = Math.min(cols.length - 2, Math.floor(t));
    const f = t - i;
    for (let x = 0; x < w; x++) {
      g.fillStyle = f * 16 > BAYER[(y % 4) * 4 + (x % 4)] ? cols[i + 1] : cols[i];
      g.fillRect(x0 + x, y0 + y, 1, 1);
    }
  }
}

function cloudSprite(r: number, light: string, shade: string) {
  const w = r * 4, h = r * 2 + 2, c = mk(w, h), g = ctx2d(c);
  const blobs = [[r * 1.1, r * 1.3, r * 0.8], [r * 2, r, r], [r * 2.9, r * 1.35, r * 0.75]];
  for (let y = 0; y < h - 1; y++)
    for (let x = 0; x < w; x++)
      if (blobs.some(([bx, by, br]) => (x - bx) ** 2 + (y - by) ** 2 < br * br)) {
        g.fillStyle = y > h * 0.7 ? shade : light;
        g.fillRect(x, y, 1, 1);
      }
  return c;
}

const CAT = ["..o....o....", ".oco..oco...", ".occoooccoo.", "occcccccccco", "occcccccccco", "occcpcccccoot", "occcccccccooto", ".oooooooooo.."];
const CATC: Record<string, string> = { o: "#3a3a35", c: "#f6efe0", p: "#e8a7a0", t: "#8a8578" };

function drawCat(g: CanvasRenderingContext2D, cx: number, cy: number, t: number, awake: boolean) {
  CAT.forEach((row, y) => {
    for (let x = 0; x < row.length; x++) {
      const ch = row[x];
      if (!CATC[ch]) continue;
      if (ch === "t" && y === 5 && Math.floor(t / 1800) % 3 === 0) continue;
      g.fillStyle = CATC[ch];
      g.fillRect(cx + x, cy + y, 1, 1);
    }
  });
  g.fillStyle = "#2a2a26";
  if (awake) {
    g.fillRect(cx + 3, cy + 4, 1, 1);
    g.fillRect(cx + 8, cy + 4, 1, 1);
  } else {
    g.fillRect(cx + 2, cy + 4, 2, 1);
    g.fillRect(cx + 7, cy + 4, 2, 1);
    // a slow "z" floating up
    const k = (t % 3600) / 3600;
    g.globalAlpha = 1 - k;
    g.fillStyle = "#566151";
    const zx = cx + 11 + Math.round(k * 3), zy = cy - 2 - Math.round(k * 6);
    g.fillRect(zx, zy, 3, 1);
    g.fillRect(zx + 1, zy + 1, 1, 1);
    g.fillRect(zx, zy + 2, 3, 1);
    g.globalAlpha = 1;
  }
}

type Cloud = { s: HTMLCanvasElement; x: number; y: number; v: number; depth: number };

export class DayScene {
  private g: CanvasRenderingContext2D;
  private W = 0;
  private H = 0;
  private hz = 0;
  private sky!: HTMLCanvasElement;
  private far!: HTMLCanvasElement;
  private near!: HTMLCanvasElement;
  private clouds: Cloud[] = [];
  private blades: { x: number; h: number; ph: number }[] = [];
  private trainT = -1e9;
  progress = 0; // 0 while the hero is in view, 1 once it has scrolled away
  pointer = { x: -1e4, y: -1e4 };
  constructor(private el: HTMLCanvasElement, private golden = false) {
    this.g = ctx2d(el);
  }
  resize() {
    const r = this.el.getBoundingClientRect();
    this.W = Math.max(40, Math.ceil(r.width / CELL));
    this.H = Math.max(40, Math.ceil(r.height / CELL));
    this.el.width = this.W;
    this.el.height = this.H;
    this.build();
  }
  private build() {
    const { W, H } = this;
    const hz = (this.hz = Math.round(H * 0.7));
    const skyCols = this.golden
      ? ["#7fb0d6", "#a6c6dc", "#cdd9d8", "#ecdfc0", "#f6d9a6", "#f8e6bf"]
      : ["#6fb4de", "#86c4e6", "#a3d3ec", "#c4e3ef", "#e2efea", "#f4f0dc"];
    this.sky = mk(W, hz);
    ditherBands(ctx2d(this.sky), 0, 0, W, hz, skyCols);
    // far hills, hazy blue-green, drawn taller than needed so they can slide on scroll
    this.far = mk(W, H);
    const f = ctx2d(this.far);
    for (let x = 0; x < W; x++) {
      const m = Math.round(H * 0.13 + Math.sin(x * 0.021) * H * 0.05 + Math.sin(x * 0.057 + 1) * H * 0.025);
      f.fillStyle = "#a9c8cb";
      f.fillRect(x, hz - m, 1, H - hz + m);
      f.fillStyle = "#c2d8d6";
      f.fillRect(x, hz - m, 1, 1);
    }
    // near hills with trees, the track, the field and a telephone line
    this.near = mk(W, H);
    const n = ctx2d(this.near);
    for (let x = 0; x < W; x++) {
      const m = Math.round(H * 0.05 + Math.sin(x * 0.043 + 2) * H * 0.025 + Math.sin(x * 0.13) * 2);
      n.fillStyle = "#76a57c";
      n.fillRect(x, hz - m, 1, m);
      if ((x * 7919) % 23 < 4) {
        n.fillStyle = "#5b8b62";
        n.fillRect(x, hz - m - 2, 2, 3);
      }
    }
    n.fillStyle = "#5d6b66";
    n.fillRect(0, hz - 1, W, 1);
    for (let y = hz; y < H; y++) {
      n.fillStyle = (y - hz) / (H - hz) > 0.78 ? "#5c9744" : "#86bc5f";
      n.fillRect(0, y, W, 1);
    }
    for (let k = 1; k < 40; k++) {
      const y = hz + Math.round(Math.pow(k, 1.55));
      if (y >= H * 0.95) break;
      n.fillStyle = "#74aa51";
      n.fillRect(0, y, W, 1);
    }
    const px = Math.round(W * 0.95), top = Math.round(H * 0.14), qx = Math.round(W * 0.53), qt = Math.round(H * 0.36);
    const wire = (x0: number, y0: number, x1: number, y1: number, sag: number) => {
      n.fillStyle = "#4b5754";
      for (let x = Math.min(x0, x1); x <= Math.max(x0, x1); x++) {
        const t = (x - x0) / (x1 - x0);
        n.fillRect(x, Math.round(y0 + (y1 - y0) * t + sag * 4 * t * (1 - t)), 1, 1);
      }
    };
    wire(px - 5, top + 2, qx - 3, qt + 1, 6);
    wire(px + 5, top + 2, qx + 3, qt + 1, 6);
    wire(px - 3, top + 6, qx, qt + 4, 7);
    n.fillStyle = "#3e4a47";
    n.fillRect(px - 1, top, 2, hz + 6 - top);
    n.fillRect(px - 6, top + 2, 12, 1);
    n.fillRect(px - 4, top + 6, 8, 1);
    n.fillRect(qx, qt, 1, hz - qt);
    n.fillRect(qx - 3, qt + 1, 7, 1);
    this.clouds = [0, 1, 2, 3, 4].map((i) => ({
      s: cloudSprite(Math.round(H * (0.04 + (i % 2) * 0.022)), "#fbfaf4", "#dfeaee"),
      x: (i * 0.23 + 0.03) * W,
      y: H * (0.08 + (i % 3) * 0.085),
      v: 0.012 + i * 0.005,
      depth: 0.4 + (i % 3) * 0.3,
    }));
    this.blades = [];
    for (let x = 0; x < W; x += 2) this.blades.push({ x, h: 2 + ((x * 31) % 4), ph: x * 0.3 });
  }
  draw(t: number, moving: boolean) {
    const { g, W, H, hz } = this;
    if (!W) return;
    const p = this.progress;
    g.clearRect(0, 0, W, H);
    g.drawImage(this.sky, 0, 0);
    for (const c of this.clouds) {
      if (moving) c.x += c.v;
      if (c.x > W + 4) c.x = -c.s.width;
      g.drawImage(c.s, Math.round(c.x - p * 24 * c.depth), Math.round(c.y + p * 10 * c.depth));
    }
    g.drawImage(this.far, 0, Math.round(p * 10));
    // the train runs along the track every half minute
    const k = (t - this.trainT) / 15000;
    if (k >= 0 && k <= 1) {
      const x0 = Math.round(-45 + k * (W + 90)), y = hz - 6 + Math.round(p * 4);
      for (let c = 0; c < 2; c++) {
        const x = x0 + c * 22;
        g.fillStyle = "#f2efe4"; g.fillRect(x, y, 20, 5);
        g.fillStyle = "#2f7a33"; g.fillRect(x, y + 3, 20, 1);
        g.fillStyle = "#7fb5d4";
        for (let w = 2; w < 18; w += 4) g.fillRect(x + w, y + 1, 2, 1);
        g.fillStyle = "#3a3a35"; g.fillRect(x + 2, y + 5, 2, 1); g.fillRect(x + 16, y + 5, 2, 1);
      }
    } else if (moving && t - this.trainT > 30000) this.trainT = t;
    g.drawImage(this.near, 0, Math.round(p * 4));
    const wind = 0.25 + 0.15 * Math.sin(t * 0.0004);
    g.fillStyle = "#4f8a3c";
    for (const b of this.blades) {
      const lean = moving ? Math.round(Math.sin(t * 0.0016 + b.ph) * wind * 4) : 0;
      g.fillRect(b.x + (lean > 0 ? 1 : 0), H - b.h, 1, b.h - 1);
      g.fillRect(b.x + lean, H - b.h - 1, 1, 1);
    }
    const cx = Math.round(W * 0.05), cy = H - 12;
    const near = Math.abs(this.pointer.x - (cx + 6)) < 16 && Math.abs(this.pointer.y - (cy + 4)) < 14;
    drawCat(g, cx, cy, t, near);
    // the afternoon warms as the hero scrolls away
    if (p > 0) {
      g.fillStyle = `rgba(246, 176, 96, ${Math.min(0.32, p * 0.32)})`;
      g.fillRect(0, 0, W, H);
    }
  }
}

type Fly = { x: number; y: number; vx: number; vy: number; ph: number; tx: number; ty: number };

export class DuskScene {
  private g: CanvasRenderingContext2D;
  private W = 0;
  private H = 0;
  private bg!: HTMLCanvasElement;
  private flies: Fly[] = [];
  gather = false;
  pointer = { x: -1e4, y: -1e4 };
  constructor(private el: HTMLCanvasElement) {
    this.g = ctx2d(el);
  }
  resize() {
    const r = this.el.getBoundingClientRect();
    this.W = Math.max(40, Math.ceil(r.width / CELL));
    this.H = Math.max(40, Math.ceil(r.height / CELL));
    this.el.width = this.W;
    this.el.height = this.H;
    const { W, H } = this;
    this.bg = mk(W, H);
    const b = ctx2d(this.bg);
    ditherBands(b, 0, 0, W, H, ["#f6f5ee", "#f2dcae", "#e7b98a", "#b89aa0", "#6f6f93", "#3a4a6b", "#1d2a3c", "#121a26"]);
    // the setting sun, half behind the hills
    const sx = Math.round(W * 0.7), sy = Math.round(H * 0.74), sr = Math.round(H * 0.12);
    for (let y = -sr; y <= sr; y++)
      for (let x = -sr; x <= sr; x++)
        if (x * x + y * y <= sr * sr) {
          b.fillStyle = y < -sr * 0.4 ? "#fbe7b5" : "#f6c98a";
          if (y % 3 === 0 && y > 0) continue;
          b.fillRect(sx + x, sy + y, 1, 1);
        }
    const hills = (base: number, amp: number, freq: number, ph: number, col: string) => {
      b.fillStyle = col;
      for (let x = 0; x < W; x++) {
        const h = Math.round(base + Math.sin(x * freq + ph) * amp + Math.sin(x * freq * 2.7 + ph) * amp * 0.3);
        b.fillRect(x, H - h, 1, h);
      }
    };
    hills(H * 0.3, H * 0.05, 0.03, 1, "#2a3f45");
    hills(H * 0.2, H * 0.04, 0.045, 3, "#1c3328");
    // a small house with a lit window on the far hill
    const hx = Math.round(W * 0.18), hy = Math.round(H - H * 0.29);
    b.fillStyle = "#13241b"; b.fillRect(hx, hy - 6, 12, 7);
    for (let i = 0; i < 7; i++) b.fillRect(hx - 1 + i, hy - 7 - i, 14 - i * 2, 1);
    b.fillStyle = "#f6c98a"; b.fillRect(hx + 3, hy - 4, 2, 2); b.fillRect(hx + 8, hy - 4, 2, 2);
    hills(H * 0.11, H * 0.025, 0.06, 5, "#132219");
    this.flies = Array.from({ length: Math.round(W / 6) }, () => ({
      x: Math.random() * W, y: H * (0.45 + Math.random() * 0.5), vx: 0, vy: 0, ph: Math.random() * 6.28, tx: 0, ty: 0,
    }));
    // the ramya mark, two cells per mark pixel, above the middle of the hills
    const s = 2, mw = MARK[0].length * s, mh = MARK.length * s;
    const pts: [number, number][] = [];
    MARK.forEach((row, y) => [...row].forEach((c, x) => { if (c === "#" && (x + y) % 2 === 0) pts.push([x * s, y * s]); }));
    const ox = Math.round(W / 2 - mw / 2), oy = Math.round(H * 0.5 - mh / 2);
    pts.sort(() => Math.random() - 0.5);
    this.flies.forEach((f, i) => {
      const p = pts[i % pts.length];
      f.tx = ox + p[0]; f.ty = oy + p[1];
    });
    while (this.flies.length < pts.length) {
      const p = pts[this.flies.length];
      this.flies.push({ x: Math.random() * W, y: H * (0.5 + Math.random() * 0.4), vx: 0, vy: 0, ph: Math.random() * 6.28, tx: ox + p[0], ty: oy + p[1] });
    }
  }
  draw(t: number, moving: boolean) {
    const { g, W, H } = this;
    if (!W) return;
    g.drawImage(this.bg, 0, 0);
    for (const f of this.flies) {
      if (moving) {
        const dx = f.x - this.pointer.x, dy = f.y - this.pointer.y, d2 = dx * dx + dy * dy;
        if (d2 < 120) { const d = Math.sqrt(d2) || 1; f.vx += (dx / d) * 0.5; f.vy += (dy / d) * 0.5; }
        if (this.gather) {
          f.vx = f.vx * 0.86 + (f.tx - f.x) * 0.02;
          f.vy = f.vy * 0.86 + (f.ty - f.y) * 0.02;
        } else {
          f.vx = f.vx * 0.96 + Math.sin(t * 0.0007 + f.ph) * 0.012;
          f.vy = f.vy * 0.96 + Math.cos(t * 0.0009 + f.ph * 1.3) * 0.012;
          if (f.y < H * 0.35) f.vy += 0.01;
          if (f.y > H - 2) f.vy -= 0.02;
          if (f.x < 0) f.x = W; if (f.x > W) f.x = 0;
        }
        f.x += f.vx; f.y += f.vy;
      }
      const glow = 0.55 + 0.45 * Math.sin(t * 0.003 + f.ph * 3);
      const x = Math.round(f.x), y = Math.round(f.y);
      g.globalAlpha = glow * 0.35;
      g.fillStyle = "#c8f27a";
      g.fillRect(x - 1, y, 3, 1); g.fillRect(x, y - 1, 1, 3);
      g.globalAlpha = 0.4 + glow * 0.6;
      g.fillStyle = "#eaffb0";
      g.fillRect(x, y, 1, 1);
    }
    g.globalAlpha = 1;
  }
}

/* ---------------- shapes the leaves can gather into ---------------- */

type Draw = (c: CanvasRenderingContext2D, w: number, h: number, font: string) => void;
const fitText = (txt: string): Draw => (c, w, h, font) => {
  let s = h * 0.82;
  c.font = `700 ${s}px ${font}`;
  while (c.measureText(txt).width > w * 0.94 && s > 6) { s -= 1; c.font = `700 ${s}px ${font}`; }
  c.textAlign = "center"; c.textBaseline = "middle";
  c.fillText(txt, w / 2, h / 2 + 1);
};
const sq = (w: number, h: number) => Math.min(w, h);

export const SHAPES: Record<string, Draw> = {
  ramya: fitText("ramya"),
  "48": fitText("4.8×"),
  "40b": fitText("40B"),
  free: fitText("₹0"),
  mark: (c, w, h) => {
    const s = Math.floor(sq(w, h) / 22) || 1, mw = 20 * s, mh = 22 * s, ox = (w - mw) / 2, oy = (h - mh) / 2;
    MARK.forEach((row, y) => [...row].forEach((ch, x) => { if (ch === "#") c.fillRect(ox + x * s, oy + y * s, s, s); }));
  },
  chip: (c, w, h) => {
    const s = sq(w, h) * 0.6, x = (w - s) / 2, y = (h - s) / 2;
    c.fillRect(x, y, s, s); c.clearRect(x + 3, y + 3, s - 6, s - 6); c.fillRect(x + s * 0.3, y + s * 0.3, s * 0.4, s * 0.4);
    for (let i = 0; i < 5; i++) {
      const p = s * (0.12 + i * 0.19);
      c.fillRect(x + p, y - 7, 2, 6); c.fillRect(x + p, y + s + 1, 2, 6); c.fillRect(x - 7, y + p, 6, 2); c.fillRect(x + s + 1, y + p, 6, 2);
    }
  },
  term: (c, w, h, font) => {
    const bw = Math.min(w * 0.9, h * 1.3), bh = bw * 0.66, x = (w - bw) / 2, y = (h - bh) / 2;
    c.fillRect(x, y, bw, 6); c.fillRect(x, y, 2, bh); c.fillRect(x + bw - 2, y, 2, bh); c.fillRect(x, y + bh - 2, bw, 2);
    c.textAlign = "left"; c.textBaseline = "middle"; c.font = `700 ${bh * 0.46}px ${font}`;
    c.fillText(">_", x + bw * 0.14, y + bh * 0.58);
  },
  lock: (c, w, h) => {
    const s = sq(w, h) * 0.5, x = (w - s) / 2, y = h * 0.42;
    c.fillRect(x, y, s, s * 0.8); c.clearRect(x + s * 0.44, y + s * 0.22, s * 0.12, s * 0.34);
    c.lineWidth = 3; c.strokeStyle = "#fff"; c.beginPath(); c.arc(w / 2, y, s * 0.3, Math.PI, 0); c.stroke();
    c.fillRect(w / 2 - s * 0.3 - 1.5, y - 1, 3, 3); c.fillRect(w / 2 + s * 0.3 - 1.5, y - 1, 3, 3);
  },
  log: (c, w, h) => {
    const s = sq(w, h) * 0.7, x = (w - s * 0.8) / 2, y = (h - s) / 2;
    c.fillRect(x, y, s * 0.8, 2); c.fillRect(x, y, 2, s); c.fillRect(x + s * 0.8 - 2, y, 2, s); c.fillRect(x, y + s - 2, s * 0.8, 2);
    for (let i = 0; i < 5; i++) c.fillRect(x + s * 0.14, y + s * (0.18 + i * 0.15), s * (i % 2 ? 0.38 : 0.52), 2);
    // the rewind arrow
    c.fillRect(x + s * 0.5, y + s * 0.82, s * 0.2, 2);
    c.fillRect(x + s * 0.48, y + s * 0.78, 2, 2); c.fillRect(x + s * 0.48, y + s * 0.86, 2, 2);
  },
  route: (c, w, h) => {
    const s = sq(w, h), cx = w / 2, cy = h / 2, r = s * 0.09;
    const dot = (x: number, y: number) => { c.beginPath(); c.arc(x, y, r, 0, 6.29); c.fill(); };
    dot(cx - s * 0.32, cy); dot(cx + s * 0.32, cy - s * 0.28); dot(cx + s * 0.32, cy); dot(cx + s * 0.32, cy + s * 0.28);
    c.fillRect(cx - s * 0.32, cy - 1, s * 0.3, 2);
    c.fillRect(cx - s * 0.02, cy - s * 0.28, 2, s * 0.56);
    for (const dy of [-0.28, 0, 0.28]) c.fillRect(cx - s * 0.02, cy + s * dy - 1, s * 0.34, 2);
  },
  cat: (c, w, h) => {
    const r = sq(w, h) * 0.3, cx = w / 2, cy = h * 0.58;
    c.beginPath(); c.ellipse(cx, cy, r * 1.25, r, 0, 0, 6.29); c.fill();
    for (const sgn of [-1, 1]) { c.beginPath(); c.moveTo(cx + sgn * r * 1.15, cy - r * 0.3); c.lineTo(cx + sgn * r * 0.95, cy - r * 1.45); c.lineTo(cx + sgn * r * 0.3, cy - r * 0.85); c.fill(); }
    c.clearRect(cx - r * 0.6, cy - r * 0.15, 4, 3); c.clearRect(cx + r * 0.45, cy - r * 0.15, 4, 3); c.clearRect(cx - 1, cy + r * 0.25, 3, 2);
  },
  cup: (c, w, h) => {
    const s = sq(w, h), cw = s * 0.5, ch = s * 0.32, x = w / 2 - cw / 2 - s * 0.06, y = h * 0.46;
    c.fillRect(x, y, cw, ch); c.beginPath(); c.ellipse(x + cw / 2, y + ch, cw / 2, ch * 0.35, 0, 0, 3.15); c.fill();
    c.lineWidth = 3; c.strokeStyle = "#fff"; c.beginPath(); c.arc(x + cw + 1, y + ch * 0.45, ch * 0.3, -1.6, 1.6); c.stroke();
    c.fillRect(x - cw * 0.2, y + ch * 1.4, cw * 1.4, 2);
    for (let k = 0; k < 3; k++) for (let j = 0; j < s * 0.22; j++) c.fillRect(x + cw * (0.25 + k * 0.25) + Math.sin(j * 0.5 + k) * 2, y - 4 - j, 2, 1);
  },
  heart: (c, w, h) => {
    const s = sq(w, h) * 0.32, cx = w / 2, cy = h * 0.45;
    c.beginPath(); c.arc(cx - s * 0.5, cy, s * 0.55, 0, 6.29); c.arc(cx + s * 0.5, cy, s * 0.55, 0, 6.29); c.fill();
    c.beginPath(); c.moveTo(cx - s * 1.05, cy + s * 0.12); c.lineTo(cx, cy + s * 1.25); c.lineTo(cx + s * 1.05, cy + s * 0.12); c.fill();
  },
  check: (c, w, h) => {
    const s = sq(w, h) * 0.6, x = (w - s) / 2, y = (h - s) / 2;
    c.lineWidth = s * 0.14; c.strokeStyle = "#fff"; c.lineCap = "square";
    c.beginPath(); c.moveTo(x + s * 0.08, y + s * 0.55); c.lineTo(x + s * 0.38, y + s * 0.85); c.lineTo(x + s * 0.95, y + s * 0.18); c.stroke();
  },
  arrow: (c, w, h) => {
    const s = sq(w, h) * 0.66, x = (w - s) / 2, y = (h - s) / 2;
    c.fillRect(x + s * 0.42, y, s * 0.16, s * 0.55);
    c.beginPath(); c.moveTo(x + s * 0.15, y + s * 0.45); c.lineTo(x + s * 0.5, y + s * 0.8); c.lineTo(x + s * 0.85, y + s * 0.45); c.fill();
    c.fillRect(x, y + s * 0.9, s, s * 0.1);
  },
};

export const TONES: Record<string, string[]> = {
  moss: ["#2f7a33", "#4fae3c", "#5fbf4a", "#7fbd5a", "#a9d67a"],
  sea: ["#1f5f8f", "#2f8fd0", "#4aa3e0", "#7fc4e8", "#3f9e8a"],
  mix: ["#2f7a33", "#4fae3c", "#7fbd5a", "#3f9e8a", "#2f8fd0", "#7fc4e8"],
  night: ["#5fbf4a", "#8fdc6a", "#c8f27a", "#7fd3ff", "#4aa3e0"],
};
const FREE_TONE = ["#4fae3c", "#7fbd5a", "#a9d67a", "#2f7a33", "#7fc4e8"];

type Leaf = { x: number; y: number; vx: number; vy: number; a: number; ta: number; c: string; tx: number; ty: number; mode: 0 | 1 | 2; sp: number; ph: number };
type Anchor = { el: HTMLElement; shapes: string[]; tone: string };

export class LeafField {
  private g: CanvasRenderingContext2D;
  private W = 0;
  private H = 0;
  private leaves: Leaf[] = [];
  private active: Anchor | null = null;
  private shapeIdx = 0;
  private shapeAt = 0;
  private pts: [number, number][] = [];
  private cache = new Map<string, [number, number][]>();
  private lastPick = 0;
  pointer = { x: -1e4, y: -1e4 };
  font = "sans-serif";
  constructor(private el: HTMLCanvasElement, private anchors: Anchor[], private freeCount: number) {
    this.g = ctx2d(el);
  }
  resize() {
    this.W = Math.ceil(window.innerWidth / CELL);
    this.H = Math.ceil(window.innerHeight / CELL);
    this.el.width = this.W;
    this.el.height = this.H;
    this.cache.clear();
    if (!this.leaves.length) for (let i = 0; i < this.freeCount; i++) this.leaves.push(this.leaf(true, FREE_TONE));
    this.active = null;
  }
  private leaf(anywhere: boolean, tone: string[]): Leaf {
    return {
      x: anywhere ? Math.random() * this.W : -2 - Math.random() * 20,
      y: Math.random() * this.H,
      vx: 0.2, vy: 0, a: anywhere ? 0.55 : 0, ta: 0.55,
      c: tone[(Math.random() * tone.length) | 0], tx: 0, ty: 0, mode: 0,
      sp: 0.55 + Math.random() * 0.45, ph: Math.random() * 6.28,
    };
  }
  /** the page scrolled by dy pixels: free leaves keep a little of the world's motion */
  scrolled(dy: number) {
    const k = (dy / CELL) * 0.45;
    for (const l of this.leaves) if (l.mode !== 1) { l.y -= k; l.vy -= dy * 0.0025; }
  }
  /** a little gust of leaves where the visitor clicked */
  burst(cx: number, cy: number) {
    const x = cx / CELL, y = cy / CELL;
    for (let i = 0; i < 14; i++) {
      const l = this.leaf(true, TONES.mix);
      const a = Math.random() * 6.28, v = 0.6 + Math.random() * 1.4;
      l.x = x; l.y = y; l.vx = Math.cos(a) * v; l.vy = Math.sin(a) * v - 0.6; l.a = 1; l.ta = 0; l.mode = 2;
      this.leaves.push(l);
    }
  }
  private sample(name: string, w: number, h: number) {
    const key = `${name}:${w}:${h}`;
    const hit = this.cache.get(key);
    if (hit) return hit;
    const c = mk(w, h), g = ctx2d(c);
    g.fillStyle = "#fff";
    (SHAPES[name] || SHAPES.mark)(g, w, h, this.font);
    const d = g.getImageData(0, 0, w, h).data, pts: [number, number][] = [];
    for (let y = 1; y < h - 1; y += 3) for (let x = 1; x < w - 1; x += 3) if (d[(y * w + x) * 4 + 3] > 120) pts.push([x - 1, y - 1]);
    for (let i = pts.length - 1; i > 0; i--) { const j = (Math.random() * (i + 1)) | 0; [pts[i], pts[j]] = [pts[j], pts[i]]; }
    this.cache.set(key, pts);
    return pts;
  }
  private pick(now: number) {
    if (now - this.lastPick < 180) return;
    this.lastPick = now;
    const vh = window.innerHeight;
    let best: Anchor | null = null, bestD = Infinity;
    for (const a of this.anchors) {
      const r = a.el.getBoundingClientRect();
      if (r.width < 24 || r.bottom < vh * 0.18 || r.top > vh * 0.82) continue;
      const d = Math.abs(r.top + r.height / 2 - vh / 2);
      if (d < bestD) { bestD = d; best = a; }
    }
    if (best !== this.active) {
      this.active = best;
      this.shapeIdx = 0;
      this.assign(now);
    }
  }
  private assign(now: number) {
    this.shapeAt = now;
    for (const l of this.leaves) if (l.mode === 1) { l.mode = 2; l.vx += 0.4 + Math.random() * 0.8; l.vy -= Math.random() * 0.6; }
    if (!this.active) { this.pts = []; return; }
    const r = this.active.el.getBoundingClientRect();
    const w = Math.max(8, Math.round(r.width / CELL)), h = Math.max(8, Math.round(r.height / CELL));
    this.pts = this.sample(this.active.shapes[this.shapeIdx % this.active.shapes.length], w, h);
    const tone = TONES[this.active.tone] || TONES.mix;
    // reuse leaves that are drifting nearby first, then bring new ones in on the wind
    const pool = this.leaves.filter((l) => l.mode !== 1);
    for (let i = 0; i < this.pts.length; i++) {
      let l = pool[i];
      if (!l) { l = this.leaf(false, tone); l.x = Math.random() < 0.5 ? -2 - Math.random() * 30 : Math.random() * this.W; l.y = Math.random() < 0.5 ? Math.random() * this.H : this.H + 4; this.leaves.push(l); }
      l.mode = 1; l.ta = 0.95; l.tx = this.pts[i][0]; l.ty = this.pts[i][1];
      l.c = tone[(Math.random() * tone.length) | 0];
      l.vx += (Math.random() - 0.5) * 2; l.vy += (Math.random() - 0.5) * 2;
    }
  }
  frame(t: number) {
    const { g, W, H } = this;
    this.pick(t);
    if (this.active && this.active.shapes.length > 1 && t - this.shapeAt > 4200) { this.shapeIdx++; this.assign(t); }
    let ox = 0, oy = 0;
    if (this.active) { const r = this.active.el.getBoundingClientRect(); ox = r.left / CELL; oy = r.top / CELL; }
    const wind = 0.22 + 0.14 * Math.sin(t * 0.0004);
    g.clearRect(0, 0, W, H);
    let free = 0;
    for (let i = this.leaves.length - 1; i >= 0; i--) {
      const l = this.leaves[i];
      const dx = l.x - this.pointer.x, dy = l.y - this.pointer.y, d2 = dx * dx + dy * dy;
      if (d2 < 150) { const d = Math.sqrt(d2) || 1, f = ((150 - d2) / 150) * 0.9; l.vx += (dx / d) * f; l.vy += (dy / d) * f; }
      if (l.mode === 1) {
        l.vx = l.vx * 0.85 + (ox + l.tx - l.x) * 0.024 * l.sp;
        l.vy = l.vy * 0.85 + (oy + l.ty - l.y) * 0.024 * l.sp;
      } else {
        l.vx += (wind + 0.2 * Math.sin(t * 0.001 + l.ph) - l.vx) * 0.025;
        l.vy += (0.04 + 0.1 * Math.sin(t * 0.0021 + l.ph) - l.vy) * 0.03;
        if (l.mode === 0) {
          free++;
          if (l.x > W + 2) { l.x = -2; l.y = Math.random() * H; }
          if (l.x < -30) l.x = W;
          if (l.y > H + 2) l.y = -2;
          if (l.y < -6) l.y = H;
        } else {
          // blown away: fade, then either rejoin the drifting few or leave for good
          l.ta = 0;
          if (l.a < 0.03) {
            if (free < this.freeCount) { l.mode = 0; l.ta = 0.55; l.x = Math.random() * W; l.y = Math.random() * H; l.vx = l.vy = 0; free++; }
            else { this.leaves.splice(i, 1); continue; }
          }
        }
      }
      l.a += (l.ta - l.a) * 0.06;
      l.x += l.vx; l.y += l.vy;
      if (l.a < 0.02) continue;
      g.globalAlpha = l.a;
      g.fillStyle = l.c;
      g.fillRect(Math.round(l.x), Math.round(l.y), 2, l.mode === 1 ? 2 : 1);
    }
    g.globalAlpha = 1;
  }
}
