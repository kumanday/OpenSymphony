/** @jest-environment jsdom */
import { EvidenceHistory } from "../src/graph-history";

it("keeps observed and effective dates distinct and escapes all evidence", async () => {
  const root = document.createElement("div");
  const request = jest.fn(async (_body: Record<string, unknown>) => ({items:[{
    issue:"OSYM-8", history:[
      {kind:"dispatch",observed:"2026-10-10T12:30:00Z",payload:{reason:"<unsafe>",effective:"2026-10-01"}},
      {kind:"test_file",observed:"2026-10-10T12:31:00Z",payload:{repository:"github:x/y",path:"tests/parser.rs"}},
    ],
  }]}));
  const render = () => {
    root.innerHTML = history.render({issue:"OSYM-8"});
    history.bind(root,request);
  };
  const history = new EvidenceHistory(render);
  render();
  root.querySelector("button")!.click();
  await Promise.resolve();
  expect(root.textContent).toContain("seen 2026-10-10");
  expect(root.textContent).toContain("Effective 2026-10-01");
  expect(root.querySelector("unsafe")).toBeNull();
  expect(root.querySelector("[data-code-deeplink]")).toBeTruthy();
  root.querySelector<HTMLInputElement>("[data-history-through]")!.value = "2026-10-11";
  root.querySelector<HTMLInputElement>("[data-history-compare]")!.value = "2026-10-01";
  root.querySelector<HTMLButtonElement>("[data-history-query]")!.click();
  await Promise.resolve();
  expect(request).toHaveBeenLastCalledWith({action:"investigate",issue:"OSYM-8",as_of:"2026-10-11T23:59:59.999999999Z"});
  expect(root.textContent).toContain("New · test file");
  history.reset();
  expect(history.render({issue:"OSYM-8"})).not.toContain("parser");
});
