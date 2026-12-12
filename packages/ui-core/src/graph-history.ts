import { codeDeepLinkForFile, codeDeepLinkForSymbol, formatMemoryDeepLink, type GraphDataAdapter } from "@opensymphony/graph";
import { escapeAttr, escapeHtml } from "./html.js";

type Target = { issue: string } | { repository: string; path: string };
interface Event {
  observed: string;
  kind: string;
  payload: Record<string, string | number | null>;
}
interface Response {
  items: { issue: string; history: Event[]; truncated: boolean }[];
  truncated: boolean;
}

function eventRow(item: Event, before: string): string {
  const p = item.payload;
  const text = (value: unknown) => typeof value === "string" ? value : "";
  const repo = text(p.repository);
  const path = text(p.path);
  const symbol = text(p.symbol);
  const effective = text(p.effective ?? p.merged ?? p.completed);
  const revision = text(p.sha);
  let label = text(p.finding ?? p.title ?? p.reason ?? p.state ?? p.action ?? p.name ?? p.path);
  if (item.kind === "pull_request") label = repo + " #" + p.number;
  let link = "";
  if (p.concept) {
    link = `data-memory-deeplink="${escapeAttr(formatMemoryDeepLink({ bundleId: "local-default", conceptId: String(p.concept) }))}"`;
  } else if (repo && path) {
    const url = symbol ? codeDeepLinkForSymbol(repo,symbol,{ mode:"neighborhood" }) : codeDeepLinkForFile(repo,path);
    link = `data-code-deeplink="${escapeAttr(url)}"`;
  }
  const isNew = before && Date.parse(item.observed) > Date.parse(before + "T23:59:59.999Z");
  return `<li>
    <small>${isNew ? "New · " : ""}${escapeHtml(item.kind.replaceAll("_"," "))} · seen ${escapeHtml(item.observed.slice(0,10))}</small>
    <div>${escapeHtml(label)}${revision ? ` <code title="${escapeAttr(revision)}">${escapeHtml(revision.slice(0,10))}</code>` : ""}</div>
    ${effective ? `<small>Effective ${escapeHtml(effective)}</small>` : ""}
    ${p.source ? `<small>${escapeHtml(String(p.source))}</small>` : ""}
    ${link ? `<button type="button" ${link}>Open current ${symbol ? "symbol" : path ? "file" : "capsule"}</button>` : ""}
  </li>`;
}

export class EvidenceHistory {
  private epoch = 0;
  private target = "";
  private through = "";
  private compare = "";
  private pending = false;
  private result?: Response;
  private error = "";

  constructor(private readonly refresh: () => void) {}

  reset(): void {
    ++this.epoch;
    this.target = this.through = this.compare = this.error = "";
    this.result = undefined;
    this.pending = false;
  }

  render(target: Target | null): string {
    if (!target) return "";
    const key = JSON.stringify(target);
    if (this.target !== key) return `<button type="button" data-history-query="${escapeAttr(key)}">Trace project history</button>`;
    return `<section class="os-history">
      <header><strong>Evidence by observation</strong> <button data-history-close type="button">Close</button></header>
      <label>Through <input type="date" data-history-through value="${escapeAttr(this.through)}"></label>
      <label>Compare with <input type="date" data-history-compare value="${escapeAttr(this.compare)}"></label>
      <button type="button" data-history-query="${escapeAttr(key)}" ${this.pending ? "disabled" : ""}>Update</button>
      <span role="status">${this.pending ? "Loading history…" : escapeHtml(this.error)}</span>
      ${this.result?.items.map(item => `<h4><button data-task-issue-key="${escapeAttr(item.issue)}" type="button">${escapeHtml(item.issue)}</button></h4>
        <ol>${item.history.map(e => eventRow(e,this.compare)).join("")}</ol>
        ${item.truncated ? "Partial history. Narrow the date range." : ""}`).join("") ?? ""}
      ${this.result?.truncated ? "First 12 matching tasks shown." : ""}
    </section>`;
  }

  bind(root: HTMLElement, request: NonNullable<GraphDataAdapter["administer"]>): void {
    const close = root.querySelector<HTMLButtonElement>("[data-history-close]");
    if (close) close.onclick = () => { this.reset(); this.refresh(); };
    root.querySelectorAll<HTMLButtonElement>("[data-history-query]").forEach(button => {
      button.onclick = async () => {
        const key = button.dataset.historyQuery!;
        const through = root.querySelector<HTMLInputElement>("[data-history-through]")?.value ?? "";
        const compare = root.querySelector<HTMLInputElement>("[data-history-compare]")?.value ?? "";
        this.reset();
        const epoch = this.epoch;
        this.target = key;
        this.through = through;
        this.compare = compare;
        if (compare && through && compare > through) {
          this.error = "Choose a comparison date before the cutoff.";
          this.refresh();
          return;
        }
        this.pending = true;
        this.refresh();
        try {
          const result = await request({ action: "investigate", ...JSON.parse(key),
            as_of: through ? through + "T23:59:59.999999999Z" : null }) as Response;
          if (epoch !== this.epoch) return;
          this.result = result;
          if (!result.items.length) this.error = "No observed evidence at this time.";
        } catch {
          if (epoch !== this.epoch) return;
          this.error = "History unavailable. Check the local memory connection.";
        }
        this.pending = false;
        this.refresh();
      };
    });
  }
}
