/** @jest-environment jsdom */
import { GraphAdministration } from "../src/graph-administration";

describe("private graph administration", () => {
  it("drops a delayed response on connection reset", async () => {
    const root = document.createElement("div");
    let finish!: (value: unknown) => void;
    const admin = jest.fn(() => new Promise((done) => { finish = done; }));
    const render = jest.fn();
    const panel = new GraphAdministration(render, jest.fn());
    root.innerHTML = panel.render();
    panel.bind(root, admin);
    root.querySelector("button")!.click();
    panel.reset();
    finish({ count: 1, items: [{ issue: "hidden" }], jobs: [] });
    await Promise.resolve();
    expect(render).not.toHaveBeenCalled();
    expect(panel.render()).not.toContain("hidden");
  });

  it("requires a fresh preview when provider settings change", async () => {
    const root = document.createElement("div");
    const admin = jest.fn(async (req: Record<string, unknown>) =>
      req.action === "preview" ? { job: "fixture", captures: 7, archived: 4, without_pr: [] }
        : { count: 0, items: [], jobs: [] });
    const render = () => { root.innerHTML = panel.render(); panel.bind(root, admin); };
    const panel = new GraphAdministration(render, jest.fn());
    render();
    const click = async (name: string) => {
      root.querySelector<HTMLButtonElement>('[data-seed="' + name + '"]')!.click();
      await new Promise((r) => setTimeout(r, 0));
    };
    await click("open");
    root.querySelector<HTMLInputElement>("[data-seed-repo]")!.value = "github:team/project";
    await click("preview");
    expect(root.textContent).toContain("4 archived");
    root.querySelector<HTMLInputElement>("[data-seed-github]")!.checked = true;
    await click("run");
    expect(admin.mock.calls.some(([r]) => r.action === "run")).toBe(false);
    await click("run");
    expect(admin).toHaveBeenCalledWith({ action: "run", job: "fixture", github: true, repository: "github:team/project" });
  });

  it("retries only a completed job with incomplete provider lookups", async () => {
    const root = document.createElement("div");
    const admin = jest.fn(async (_req: Record<string, unknown>) => ({
      count:0, items:[], jobs:[0,1].map(lookup_gaps => ({
        repository:"github:org/app", id:String(lookup_gaps), state:"complete", lookup_gaps, github:true,
      })),
    }));
    const render = () => { root.innerHTML = panel.render(); panel.bind(root, admin); };
    const panel = new GraphAdministration(render, jest.fn());
    render();
    root.querySelector("button")!.click();
    await Promise.resolve();
    const buttons = root.querySelectorAll<HTMLButtonElement>('[data-seed="retry"]');
    expect(buttons).toHaveLength(1);
    buttons[0]!.click();
    expect(admin).toHaveBeenCalledWith({action:"retry",job:"1",github:true});
  });
});
