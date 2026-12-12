import type { GraphDataAdapter } from "@opensymphony/graph";
import { escapeAttr, escapeHtml } from "./html.js";

type Admin = NonNullable<GraphDataAdapter["administer"]>;
interface Proposal {
  issue: string;
  revision: string;
  feedback?: { action: string; observed: string }[];
  state: string;
  source: string;
  sha: string;
  lesson: { kind: string; finding: string; applies_when: string; why?: string; next_check: string; quote: string };
  evidence: { origin: string; text: string; context?: { reviews: string[]; checks: string[]; changed_tests: string[] } };
}
interface Job {
  id: string; repository: string; state: string; position: number; total: number;
  github: boolean; linear: boolean; lookup_gaps?: number; profile_required: boolean; requests: number;
  reserved_micros: number; accounted_micros: number;
}
interface Result { items: Proposal[]; jobs: Job[]; count: number; active?: string; failed?: string }
interface Preview { job: string; github_locator?: string; captures: number; archived: number; without_pr: string[] }

export class GraphAdministration {
  private open = false;
  private result?: Result;
  private preview?: Preview;
  private repository = "";
  private github = false;
  private offset = 0;
  private generation = 0;
  private message = "";
  private busy = false;
  private timer?: ReturnType<typeof setTimeout>;

  constructor(private readonly refresh: () => void, private readonly changed: () => void) {}

  reset(): void {
    ++this.generation;
    clearTimeout(this.timer);
    this.busy = this.open = this.github = false;
    this.result = this.preview = undefined;
    this.message = this.repository = "";
    this.offset = 0;
  }

  render(): string {
    if (!this.open) return `<button type="button" data-seed="open">Recover and review memory</button>`;
    const result = this.result;
    const buttons = (actions: string[], id: string) => actions.map((a) =>
      `<button type="button" data-seed="${a}" data-id="${escapeAttr(id)}" ${this.busy ? "disabled" : ""}>${escapeHtml(a)}</button>`).join(" ");
    return `<section class="os-seed" data-testid="memory-review">
      <header><strong>Memory review</strong> <button type="button" data-seed="close">Close</button></header>
      <p role="status">${escapeHtml(this.message || (this.busy ? "Reading project memory…" : ""))}</p>
      ${!result ? buttons(["refresh"], "") : `
        <details><summary>Recover PR evidence</summary>
        <label>Repository <input data-seed-repo placeholder="github:repository:team/project" value="${escapeAttr(this.repository)}"></label>
        <label><input type="checkbox" data-seed-github ${this.github ? "checked" : ""}> Read GitHub using the local CLI</label>
        <p>Local extraction only. Up to 10 issues per batch. No automatic acceptance.</p>
        ${buttons(["preview"], "")}
        ${this.preview ? `<p>${this.preview.github_locator ? escapeHtml(this.preview.github_locator) + " · " : ""}${this.preview.captures} captures · ${this.preview.archived} archived · ${this.preview.without_pr.length} without a PR</p>${buttons(["run"], this.preview.job)}` : ""}
        </details>
        ${result.failed ? `<p>Job ${escapeHtml(result.failed.slice(0, 10))} stopped. Check the local CLI for details.</p>` : ""}
        ${result.jobs.map((j) => `<div class="os-seed-job"><strong>${escapeHtml(j.repository)}</strong>
          <p>${escapeHtml(j.state)} · ${j.position} / ${j.total} · ${j.requests} model requests</p>
          ${j.requests ? `<p>Reserved $${(j.reserved_micros / 1e6).toFixed(6)} · estimated $${(j.accounted_micros / 1e6).toFixed(6)}</p>` : ""}
          ${j.state === "complete" && j.lookup_gaps ? `<p>${j.lookup_gaps} incomplete lookups · ${j.profile_required || j.linear ? "Retry with the original CLI options" : buttons(["retry"],j.id)}</p>` : ""}
          ${result.active === j.id ? buttons(["pause","cancel"], j.id) :
            ["paused","running"].includes(j.state) ? j.profile_required || j.linear ? "Resume with the original CLI profile" : buttons(["resume","cancel"], j.id) : ""}
        </div>`).join("")}
        <p>${result.count} review records ${buttons(["refresh"], "")}</p>
        ${result.items.map((p) => `<article data-revision="${escapeAttr(p.revision)}">
          <small>${escapeHtml(p.issue)} · ${escapeHtml(p.lesson.kind)} · ${escapeHtml(p.state)}</small>
          <h4>${escapeHtml(p.lesson.finding)}</h4><p>${escapeHtml(p.lesson.applies_when)}</p>
          ${p.lesson.why ? `<p>${escapeHtml(p.lesson.why)}</p>` : ""}
          <p>Check · ${escapeHtml(p.lesson.next_check)}</p>
          <blockquote>${escapeHtml(p.lesson.quote)}</blockquote>
          <details><summary>Inspect evidence</summary><p>${escapeHtml(p.source)} ${escapeHtml(p.sha)} · ${escapeHtml(p.evidence.origin)}</p>
          <pre>${escapeHtml(p.evidence.text)}</pre>
          ${p.evidence.context ? `<strong>Reviews and comments</strong><pre>${escapeHtml(p.evidence.context.reviews.join("\n") || "Unavailable")}</pre>
          <strong>Reported checks</strong><pre>${escapeHtml(p.evidence.context.checks.join("\n") || "Unavailable")}</pre>
          <strong>Changed test files</strong><pre>${escapeHtml(p.evidence.context.changed_tests.join("\n") || "None identified")}</pre>` : ""}
          </details>
          ${buttons(p.state === "pending" ? ["accept","reject"] : p.state === "accepted" ? ["useful","outdated","dispute","retire"] : ["resolve","retire"], p.revision)}
        </article>`).join("")}
        ${this.offset ? buttons(["previous"], "") : ""} ${this.offset + 15 < result.count ? buttons(["next"], "") : ""}`}
    </section>`;
  }

  bind(root: HTMLElement, admin: Admin): void {
    root.querySelectorAll<HTMLButtonElement>("[data-seed]").forEach((button) => {
      button.onclick = () => {
        const action = button.dataset.seed!;
        if (action === "close") { this.reset(); this.refresh(); return; }
        if (this.busy) return;
        this.open = true;
        if (action === "previous" || action === "next") this.offset += action === "next" ? 15 : -15;
        const id = button.dataset.id;
        const job = this.result?.jobs.find((j) => j.id === id);
        const request: Record<string, unknown> = { action };
        if (action === "preview" || action === "run") {
          const repo = root.querySelector<HTMLInputElement>("[data-seed-repo]")?.value.trim() ?? "";
          const github = !!root.querySelector<HTMLInputElement>("[data-seed-github]")?.checked;
          if (repo !== this.repository || github !== this.github) this.preview = undefined;
          this.repository = repo;
          this.github = github;
          if (action === "run" && !this.preview) request.action = "preview";
          request.repository = repo;
          request.github = github;
          if (request.action === "run") request.job = id;
        } else if (job) {
          request.job = id;
          request.github = job.github;
        } else if (id) request.revision = id;
        else request.action = "list";
        void this.execute(admin, request);
      };
    });
  }

  private async execute(admin: Admin, request: Record<string, unknown>): Promise<void> {
    const generation = ++this.generation;
    clearTimeout(this.timer);
    this.busy = true;
    this.message = "";
    try {
      if (request.action !== "list") {
        const response = await admin(request);
        if (this.generation !== generation) return;
        this.preview = request.action === "preview" ? response as Preview : undefined;
        if (request.revision) this.changed();
      }
      const result = await admin({ action: "list", offset: this.offset }) as Result;
      if (this.generation !== generation) return;
      this.result = result;
      if (result.active) this.timer = setTimeout(() => void this.execute(admin, { action: "list" }), 1500);
    } catch {
      if (this.generation === generation) this.message = "Request unavailable. Check the local admin connection and refresh before retrying.";
    } finally {
      if (this.generation === generation) { this.busy = false; this.refresh(); }
    }
  }
}
