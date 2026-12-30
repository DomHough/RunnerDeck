/* global document, window, console, performance, process */
import assert from "node:assert/strict";
import { setTimeout as sleep } from "node:timers/promises";
import { chromium } from "playwright-core";
import { preview } from "vite";

// Run after npm run build. Use a single page for the entire real-time test.
const minutes = Number(process.argv[2] ?? 120);
assert(Number.isSafeInteger(minutes) && minutes > 0, "Expected whole minutes");
const server = await preview({ preview: { host: "127.0.0.1", port: 0 } });
let browser;
try {
  browser = await chromium.launch({ channel: "chrome", headless: true });
  const page = await browser.newPage({
    viewport: { width: 1250, height: 820 },
  });
  page.setDefaultTimeout(15000);
  let error;
  page.on("pageerror", (e) => {
    error ??= e;
  });
  await page.addInitScript(() => {
    const recent = Array.from({ length: 100 }, (_, i) => ({
      name: "build-" + i,
      at: new Date(1700000000000 + i * 1000).toISOString(),
      result: "Succeeded",
      link: null,
      started: null,
    }));
    const runner = {
      id: "a/b/build",
      identity: "trial:41",
      repo: "a/b",
      path: "/tmp/runner",
      name: "build",
      running: false,
      registered: true,
      service: false,
      labels: "",
      jobs: 2000,
      recent,
      current_job: null,
      current_link: null,
      current_started: null,
    };
    const counters = (window.trial = { opens: 0, updates: 0, bytes: 0 });
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" } },
      transformCallback: () => 1,
      invoke: async (cmd, args) => {
        if (cmd === "auth_status") throw { offline: false, message: "Sign in" };
        if (cmd === "snapshot")
          return args.known
            ? null
            : { revision: "1", root: "/tmp/", issues: [], runners: [runner] };
        if (cmd === "logs") {
          const offset = args.offsets.runner?.offset ?? 0;
          let data;
          if (!offset) {
            counters.opens++;
            data =
              "2026-12-22 07:20:00Z: Job build-test completed with result: Succeeded\n".repeat(
                925,
              );
          } else {
            counters.updates++;
            data =
              "2026-12-22 07:20:01Z: Streaming diagnostic output 0123456789\n".repeat(
                384,
              );
          }
          counters.bytes += data.length;
          return [
            {
              source: "runner",
              cursor: { file: "test", offset: offset + data.length },
              data,
            },
          ];
        }
        return (
          {
            machine_labels: ["self-hosted", "macOS", "ARM64"],
            platform_name: "macos",
            app_version: "1.0.1",
          }[cmd] ?? null
        );
      },
    };
  });
  await page.goto(server.resolvedUrls.local[0]);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Performance.enable", { timeDomain: "threadTicks" });
  const mib = (bytes) => +(bytes / 2 ** 20).toFixed(3);
  // Pace each view independently. After system sleep, a deadline based on
  // the start of a cycle can already be past when the terminal opens.
  const dwell = async (seconds) => {
    for (let i = 0; i < seconds; i++) await sleep(1000);
  };
  const observe = async (minute) => {
    if (error) throw error;
    const counts = await page.evaluate(() => window.trial);
    const { metrics } = await cdp.send("Performance.getMetrics");
    const { usedSize } = await cdp.send("Runtime.getHeapUsage");
    await cdp.send("HeapProfiler.collectGarbage");
    const heap = await cdp.send("Runtime.getHeapUsage");
    const { nodes, jsEventListeners } = await cdp.send("Memory.getDOMCounters");
    const { detachedNodes } = await cdp.send("DOM.getDetachedDomNodes");
    return {
      minute,
      elapsedSeconds: +((performance.now() - start) / 1000).toFixed(2),
      ...counts,
      taskSeconds: metrics.find((m) => m.name === "TaskDuration").value,
      heapMiB: mib(usedSize),
      retainedMiB: mib(heap.usedSize),
      buffersMiB: mib(heap.backingStorageSize),
      nodes,
      listeners: jsEventListeners,
      detached: detachedNodes.length,
    };
  };
  const select = async (name) => {
    await page.evaluate(
      (text) =>
        Array.from(document.querySelectorAll("button"))
          .find((b) => b.textContent === text)
          .click(),
      name,
    );
    if (name === "Runner output") {
      await page.waitForFunction(() =>
        document
          .querySelector(".xterm-rows")
          ?.textContent.includes("build-test"),
      );
    } else {
      await page.waitForFunction(
        () =>
          !document.querySelector(".xterm") &&
          document.querySelectorAll(".step.past").length === 100 &&
          !document.querySelector(".activity-history[hidden]"),
      );
    }
  };
  await page.locator(".step.past").first().waitFor();
  const start = performance.now();
  let first,
    previousUpdates = 0;
  for (let minute = 1; minute <= minutes; minute++) {
    for (let visit = 0; visit < 15; visit++) {
      await select("Runner output");
      await dwell(1);
      await select("History");
      await dwell(1);
    }
    await select("Runner output");
    await dwell(20);
    await page.waitForFunction(() =>
      document
        .querySelector(".xterm-rows")
        ?.textContent.includes("Streaming diagnostic"),
    );
    assert.equal(
      await page.locator(".step.past").count(),
      0,
      "history retained during streaming",
    );
    await select("History");
    await dwell(9);
    const sample = await observe(minute);
    console.log(JSON.stringify(sample));
    first ??= sample;
    assert.equal(sample.opens, 16 * minute);
    assert(sample.updates > previousUpdates, "no fresh output");
    previousUpdates = sample.updates;
    assert(sample.listeners <= first.listeners + 4, "retained event listeners");
    assert(sample.nodes <= first.nodes + 50, "retained DOM nodes");
    assert(sample.detached <= first.detached, "detached nodes");
    assert(
      sample.retainedMiB <= first.retainedMiB + 8,
      "retained heap grew over 8 MiB",
    );
    await dwell(1);
  }
} finally {
  await browser?.close();
  await server.close();
}
