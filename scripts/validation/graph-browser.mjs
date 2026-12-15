// Run after npm run build --workspace=@opensymphony/desktop.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { chromium, webkit } from "playwright";

const server = createServer(async (req, res) => {
  const url = req.url.split("?")[0];
  if (url !== "/" && !/^\/assets\/[\w.-]+$/.test(url)) return res.writeHead(404).end();
  const file = url === "/" ? "index.html" : url.slice(1);
  try {
    const data = await readFile(new URL("../../apps/desktop/dist/" + file, import.meta.url));
    res.setHeader("Content-Type", file.endsWith(".html") ? "text/html" : file.endsWith(".css") ? "text/css" : "application/javascript");
    res.end(data);
  } catch { res.writeHead(404).end(); }
});
const engine = process.argv.includes("--webkit") ? webkit : chromium;
const browser = await engine.launch({ executablePath: engine === chromium ? process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH : process.env.PLAYWRIGHT_WEBKIT_EXECUTABLE_PATH });
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const url = "http://127.0.0.1:" + server.address().port + "/?fixtures";
const errors = [];
const slow = [];
const percentile = samples => samples.sort((a,b) => a - b)[Math.ceil(samples.length * .95) - 1];

// Exercise the same rendered labels on both paint backends in each theme.
// The Code Graph keeps its dark surface when the system switches to light.
async function checkGraphContrast(page, canvas, surface) {
  for (const colorScheme of ["dark", "light"]) {
    await page.emulateMedia({ colorScheme });
    const { samples, backdrop } = await canvas.evaluate(c => {
      const stage = c.closest("[data-kg-stage]");
      const style = selector => {
        const element = stage.querySelector(selector);
        if (!element) throw new Error(`Missing graph element: ${selector}`);
        return getComputedStyle(element);
      };
      const area = style(".os-kg-area-label:not([hidden])");
      const samples = [["area", area.color, area.backgroundColor]];
      const rect = c.getBoundingClientRect();
      const node = c.__kgDebug.scene.nodes.find(n =>
        n.x > 140 && n.x < rect.width - 140 && n.y > 120 && n.y < rect.height - 100);
      if (!node) throw new Error("No visible graph node for hover test");
      c.dispatchEvent(new PointerEvent("pointermove", {
        clientX: rect.x + node.x, clientY: rect.y + node.y, pointerType: "mouse",
      }));
      const label = style(".os-kg-label.is-hovered:not([hidden])");
      samples.push(["hovered node", label.color, label.backgroundColor]);
      const card = style("[data-kg-tooltip]");
      for (const tag of ["strong", "span", "em"]) {
        samples.push([tag, style("[data-kg-tooltip] " + tag).color, card.backgroundColor]);
      }
      c.dispatchEvent(new PointerEvent("pointerleave"));
      return { samples, backdrop: getComputedStyle(stage).backgroundColor };
    });
    const dark = surface === "code" || colorScheme === "dark";
    for (const [part, foreground, background] of samples) {
      const fg = luminance(foreground);
      const bg = luminance(background, backdrop);
      const ratio = dark ? (fg + 0.05) / (bg + 0.05) : (bg + 0.05) / (fg + 0.05);
      assert.ok(ratio >= 4.5, `${surface} ${colorScheme} ${part}: ${foreground} on ${background}`);
    }
  }
}

function luminance(rgb, backdrop = "rgb(0, 0, 0)") {
  const channels = rgb.match(/[\d.]+/g).map(Number);
  const base = backdrop.match(/[\d.]+/g).map(Number);
  const alpha = channels[3] ?? 1;
  const [r, g, b] = channels.slice(0, 3).map((value, i) => {
    const c = (value * alpha + base[i] * (1 - alpha)) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

try {
  for (const scale of [1,2]) for (const mode of engine === chromium ? ["auto","overlay","fault"] : ["auto"]) {
    const page = await browser.newPage({ viewport: {width:1440,height:940}, deviceScaleFactor:scale, reducedMotion:"reduce" });
    page.on("pageerror", e => errors.push(e.message));
    page.setDefaultTimeout(8000);
    if (mode === "fault") await page.addInitScript(() => {
      CanvasRenderingContext2D.prototype.drawElementImage = () => { throw new Error("paint failure"); };
    });
    await page.goto(url + (mode === "overlay" ? "&nohic" : ""));
    for (const surface of ["knowledge","code"]) {
      const view = page.locator('[data-graph-view="' + surface + '"]');
      await view.waitFor();
      await view.evaluate(el => { window.startView = performance.now(); el.click(); });
      const canvas = page.locator("canvas[data-nonblank=true]").first();
      await canvas.waitFor();
      if (mode !== "auto") await page.waitForFunction(() => document.querySelector('canvas[data-backend="overlay"]'));
      const stats = await canvas.evaluate(async c => {
        const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
        await frame();
        const ready = performance.now() - window.startView;
        const pointer = (name, id, x, y) => {
          const r = c.getBoundingClientRect();
          c.dispatchEvent(new PointerEvent("pointer" + name, {pointerType:"touch",pointerId:id,clientX:r.x+x,clientY:r.y+y, bubbles:true}));
        };
        const d = c.__kgDebug.camera.distance;
        pointer("down",1,140,210);
        pointer("down",2,250,210);
        pointer("move",2,320,210);
        const pinched = c.__kgDebug.camera.distance < d;
        pointer("up",2,320,210);
        pointer("cancel",1,140,210);
        const times = [];
        pointer("down",3,6,6);
        for (let i=0;i<32;i++) {
          await frame();
          const start = performance.now();
          pointer("move",3,6+i,6+i);
          times.push(performance.now()-start);
        }
        pointer("up",3,38,38);
        const pixels = c.getContext("2d").getImageData(0,0,c.width,c.height).data;
        const colors = new Set();
        for (let i=0;i<pixels.length;i+=100) colors.add(pixels[i]);
        return { ready, times, colors:colors.size, pinched, reduced:c.dataset.reducedMotion,
          backend:c.dataset.backend, api:typeof c.getContext("2d").drawElementImage, nodes:c.__kgDebug.nodes };
      });
      const {times, ...rest} = stats;
      const pan = percentile(times);
      console.log({engine:engine.name(),surface,mode,scale,...rest,panHandlerP95:pan});
      assert.ok(stats.colors > 3 && stats.nodes > 0 && stats.pinched && stats.reduced === "true");
      if (mode === "auto" && stats.api === "function") assert.equal(stats.backend, "drawable");
      if (stats.ready > 500 || pan > 33) slow.push({surface,mode,scale,ready:stats.ready,pan});
      await checkGraphContrast(page, canvas, surface);
      if (surface === "knowledge") {
        await page.locator("[data-camera=fit]").first().click();
        await page.locator(".os-facets summary").click();
        await page.locator("[data-atlas-filter=freshness]").selectOption("stale");
        await page.waitForFunction(() => document.querySelectorAll(".os-kg-list button").length === 3);
        await page.locator("[data-clear-facets]").click();
        await page.locator(".os-kg-area-label:visible").first().click();
        await page.getByTestId("knowledge-graph-breadcrumb").waitFor();
        const search = page.locator("[data-graph-search]");
        await search.focus();
        await search.press("ArrowDown");
        assert.ok(await page.locator(".os-kg-list button:focus").count());
        const selection = await page.evaluate(async () => {
          const times = [];
          for (let i = 0; i < 40; ++i) {
            const row = document.querySelectorAll(".os-kg-list button")[i % 2];
            const start = performance.now();
            row.click();
            await new Promise(resolve => requestAnimationFrame(resolve));
            times.push(performance.now() - start);
          }
          return times;
        });
        console.log({selectionToFrameP95:percentile(selection)});
        if (percentile(selection)>100) slow.push({mode,scale,selection});
        await page.keyboard.press("Escape");
      }
    }
    await page.close();
  }
  assert.deepEqual(errors, []);
  // Shared CI machines measure latency. Reference hardware gates it.
  if (process.argv.includes("--report-only")) console.log({budgetOverruns:slow});
  else assert.deepEqual(slow, []);
} finally {
  await browser.close();
  server.close();
}
