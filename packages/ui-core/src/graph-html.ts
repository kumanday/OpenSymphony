// A single pool of semantic controls serves both paint backends.
type DrawableCanvas = HTMLCanvasElement & { requestPaint?: () => void };
type Context = CanvasRenderingContext2D & {
  drawElementImage?: (element: HTMLElement, x: number, y: number, w: number, h: number) => void;
};

export interface GraphLabel {
  key: string;
  text: string;
  x: number;
  y: number;
  opacity: number;
  priority: number;
  area?: string;
  color?: string;
  node?: string;
  freshness?: string;
  selected?: boolean;
  hovered?: boolean;
  select: () => void;
  explore?: () => void;
}

interface Placement {
  button: HTMLButtonElement;
  x: number;
  y: number;
  w: number;
  h: number;
}

const layers = new WeakMap<HTMLCanvasElement, GraphHtml>();

export function graphHtml(canvas: HTMLCanvasElement, host: HTMLElement): GraphHtml {
  let layer = layers.get(canvas);
  if (layer?.host !== host) {
    layer?.dispose();
    layer = new GraphHtml(canvas, host);
    layers.set(canvas, layer);
  }
  return layer;
}

export function disposeGraphHtml(canvas: HTMLCanvasElement): void {
  layers.get(canvas)?.dispose();
  layers.delete(canvas);
}

class GraphHtml {
  private native: boolean;
  private readonly pool = new Map<string, HTMLButtonElement>();
  private readonly ctx: Context | null;
  private frame: (() => void) | null = null;
  private placements: Placement[] = [];
  private failures = 0;
  private timer?: ReturnType<typeof setTimeout>;
  private painted = false;

  constructor(private readonly canvas: DrawableCanvas, readonly host: HTMLElement) {
    // Reconciliation can replace the canvas independently of its sibling.
    // A new mount takes exclusive ownership of that imperative host.
    host.replaceChildren();
    this.ctx = canvas.getContext("2d");
    const query = new URLSearchParams(canvas.ownerDocument.defaultView?.location.search);
    this.native = typeof this.ctx?.drawElementImage === "function"
      && typeof canvas.requestPaint === "function" && !(query.has("fixtures") && query.has("nohic"));
    canvas.dataset.backend = this.native ? "drawable" : "overlay";
    if (this.native) {
      canvas.setAttribute("content", "drawable");
      canvas.addEventListener("paint", this.paint);
    }
  }

  private paint = (): void => {
    if (!this.native || !this.frame || !this.ctx) return;
    try {
      this.frame();
      for (const { button, x, y, w, h } of this.placements) {
        this.ctx.drawElementImage!(button, x, y, w, h);
      }
      this.failures = 0;
      this.painted = true;
      clearTimeout(this.timer);
    } catch {
      if (++this.failures >= 2) this.fallback();
      else this.schedule();
    }
  };

  private schedule(): void {
    if (!this.painted && !this.timer && !this.canvas.ownerDocument.hidden) {
      this.timer = setTimeout(() => {
        this.timer = undefined;
        if (!this.painted && !this.canvas.ownerDocument.hidden) this.fallback();
      }, 250);
    }
    try { this.canvas.requestPaint!(); } catch { this.fallback(); }
  }

  private fallback(): void {
    const focused = this.canvas.ownerDocument.activeElement;
    this.detach();
    this.canvas.dataset.backend = "overlay";
    for (const button of this.pool.values()) {
      button.removeAttribute("drawable");
      this.host.appendChild(button);
    }
    this.overlay();
    if (focused instanceof HTMLButtonElement && this.host.contains(focused)) focused.focus({ preventScroll: true });
  }

  private overlay(): void {
    this.frame?.();
    for (const { button, x, y } of this.placements) {
      button.style.transform = `translate3d(${x}px, ${y}px, 0)`;
    }
  }

  update(labels: GraphLabel[], width: number, height: number, frame: () => void): void {
    this.frame = frame;
    const doc = this.canvas.ownerDocument;
    const candidates = labels.filter((l) => l.x >= 0 && l.x <= width && l.y >= 0 && l.y <= height)
      .sort((a, b) => b.priority - a.priority || a.key.localeCompare(b.key)).slice(0, 80);
    const seen = new Set(candidates.map((l) => l.key));
    for (const [key, button] of this.pool) {
      if (!seen.has(key)) {
        if (doc.activeElement === button) this.canvas.focus({ preventScroll: true });
        button.remove();
        this.pool.delete(key);
      }
    }
    for (const l of candidates) {
      let button = this.pool.get(l.key);
      if (!button) {
        button = doc.createElement("button");
        button.type = "button";
        button.className = l.area ? "os-kg-area-label" : "os-kg-label";
        if (l.area) button.dataset.kgAreaLabel = l.area;
        if (l.node) button.dataset.kgNodeId = l.node;
        if (this.native) button.setAttribute("drawable", "");
        (this.native ? this.canvas : this.host).appendChild(button);
        this.pool.set(l.key, button);
      }
      if (button.textContent !== l.text) button.textContent = button.title = l.text;
      if (l.color) button.style.setProperty("--group-color", l.color);
      button.hidden = false;
      button.onclick = l.select;
      button.ondblclick = l.explore ?? null;
      button.dataset.freshness = l.freshness ?? "";
      button.style.opacity = String(l.opacity);
      button.classList.toggle("is-selected", !!l.selected);
      button.classList.toggle("is-hovered", !!l.hovered);
      if (l.node) button.setAttribute("aria-pressed", String(!!l.selected));
    }
    // Batch measurements before writing transforms. Keep the highest-priority
    // label at each location and avoid covering the bottom control strip.
    const measured = candidates.map((l) => {
      const button = this.pool.get(l.key)!;
      return { l, button, w: button.offsetWidth || 96, h: button.offsetHeight || 24 };
    });
    this.placements = [];
    for (const { l, button, w, h } of measured) {
      const x = Math.max(4, Math.min(width - w - 4, Math.round(l.x - w / 2)));
      const y = Math.max(4, Math.min(height - h - 28, Math.round(l.area ? l.y - h / 2 : l.y)));
      if (doc.activeElement !== button && this.placements.some((p) =>
        x < p.x + p.w + 4 && x + w + 4 > p.x && y < p.y + p.h + 3 && y + h + 3 > p.y)) {
        button.hidden = true;
      } else {
        this.placements.push({ button, x, y, w, h });
      }
    }
    if (this.native) this.schedule();
    else this.overlay();
  }

  private detach(): void {
    clearTimeout(this.timer);
    this.canvas.removeEventListener("paint", this.paint);
    this.canvas.removeAttribute("content");
    this.native = false;
  }

  dispose(): void {
    this.detach();
    this.frame = null;
    for (const button of this.pool.values()) button.remove();
    this.pool.clear();
    this.placements = [];
  }
}
