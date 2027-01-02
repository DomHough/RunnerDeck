/* global window, document, btoa, performance, console, innerWidth */
import { argv } from "node:process";
import { chromium } from "playwright-core";
import assert from "node:assert/strict";
import { preview } from "vite";

const server = await preview({ preview: { host: "127.0.0.1", port: 0 } });
let browser;
try {
  browser = await chromium.launch({ channel: "chrome", headless: true });
  const p = await browser.newPage({ viewport: { width: 1250, height: 820 } });
  p.setDefaultTimeout(20000);
  const errors = [];
  p.on("pageerror", (e) => errors.push(e.message));
  const diagnostic =
    "First line of scrollback\n" +
    "Runner diagnostic payload 0000000000000\n".repeat(1500) +
    "2026-12-22 07:20:00Z: Job build completed with result: Succeeded\n" +
    "Latest output ✓";
  await p.addInitScript((payload) => {
    let buildProfile = "off";
    const localQueue = ["alpha", "beta"].map((runner, slot) => ({
      slot,
      runner,
      repo: slot ? "a/b" : "c/d",
      ticket: "job-" + slot,
      run: slot
        ? {
            workflow: "Engine checks",
            branch: "feature/queue",
            number: "782",
            id: "9876543210",
          }
        : null,
      threads: 0,
      wait: 15,
    }));
    const runner = {
      id: "a/b/build",
      identity: "first:41",
      repo: "a/b",
      path: "/runners/a/b/build",
      name: "build",
      running: true,
      registered: true,
      labels: "",
      service: false,
      jobs: 0,
      recent: [],
      current_job: null,
      current_link: null,
      current_started: null,
    };
    window.model = {
      runner,
      active: false,
      scans: 0,
      logs: [],
      actions: [],
      labels: [],
      outputs: 0,
    };
    Object.defineProperty(window.navigator, "clipboard", {
      value: {
        writeText: async (value) => {
          window.model.copied = value;
        },
      },
    });
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" } },
      transformCallback: () => 1,
      invoke: async (cmd, args) => {
        const m = window.model;
        switch (cmd) {
          case "global_pause":
            if (args.request === "pause") {
              m.pause = {
                until: Math.floor(Date.now() / 1000) + args.minutes * 60,
                targets: [],
                resuming: false,
                immediate: false,
              };
            }
            if (args.request === "resume") m.pause = null;
            return m.pause ?? null;
          case "snapshot": {
            const revision = JSON.stringify(runner);
            if (args?.known === revision) return null;
            return {
              revision,
              root: "/runners",
              issues: [],
              runners: [
                { ...runner },
                {
                  ...runner,
                  id: "a/b/incomplete",
                  identity: "other:partial",
                  registered: false,
                  running: false,
                  name: "incomplete",
                },
              ],
            };
          }
          case "sync_labels":
            return {
              defaults: ["self-hosted", "Linux", "X64"],
              custom: runner.labels,
              busy: m.active,
              status: runner.running ? "online" : "offline",
            };
          case "job_queue":
            return { jobs: [], held: [], requests: 1, failed: [] };
          case "workflow_sources":
            m.scans++;
            return {
              branch: "main",
              sha: "a".repeat(40),
              files: {
                "ci.yml": btoa(
                  "name: Checks\njobs:\n  build:\n    runs-on: [self-hosted, Linux, docker]\n  mac:\n    runs-on: macos-15\n",
                ),
              },
              warnings: [],
            };
          case "open_workflow":
            m.source = args;
            return;
          case "recent_jobs":
            return [
              {
                name: "Release",
                labels: ["linux"],
                run: "23",
                date: "2026-12-24",
                branch: "main",
              },
            ];
          case "add_runner_labels":
            m.labels.push(args);
            runner.labels = args.labels;
            return;
          case "runner_action":
            m.actions.push(args);
            return m.active ? { job: null, busy: true, started: null } : null;
          case "runner_storage":
            return {
              builds: 0,
              tools: 64,
              checkout: 0,
              logs: 32,
              other: 12,
              available: 2 ** 30,
              present: !m.cleaned,
              detached: [".runnerdeck-clean-old"],
              last_attempt: "Cleanup skipped",
            };
          case "save_storage_policy":
            m.policy = args;
            return;
          case "build_cache":
            if (args.request.action === "save") m.cache = args.request;
            return {
              dependencies: false,
              compiler: false,
              available: true,
              limit: 10,
              path: "/cache",
              bytes: null,
              stats: null,
              ...m.cache,
            };
          case "sccache_tool":
            if (args.install) m.sccache = "/managed/sccache";
            return m.sccache ?? null;
          case "storage_policy":
            return ["retain", null];
          case "completion_hook":
            if (args.enabled != null) m.hook = args.enabled;
            return m.hook ?? false;
          case "clean_workspace":
            m.cleaned = args;
            return;
          case "logs": {
            if (m.logs.length === 32) m.logs.shift();
            m.logs.push(args);
            if (args.archive || args.offsets.runner) return [];
            m.outputs++;
            return [
              {
                source: "runner",
                cursor: {
                  file: "file1",
                  offset: new window.TextEncoder().encode(payload).length,
                },
                data: payload,
              },
            ];
          }
          case "open_job":
            m.openedRun = args.url;
            return;
          case "resource_manager":
            buildProfile = args.profile ?? buildProfile;
            if (args.next === localQueue[1].ticket) localQueue.reverse();
            return {
              profile: buildProfile,
              tasks: buildProfile === "off" ? [] : localQueue,
              history: [],
              hooks: { configured: 1, restart: ["build"], warnings: [] },
            };
          case "performance_snapshot":
            return [
              {
                at: Date.now(),
                cores: 8,
                cpu: 87.4,
                memory: 12 * 2 ** 30,
                total: 16 * 2 ** 30,
                swap: 2 ** 30,
                workers: [
                  {
                    id: runner.id,
                    seconds: 75,
                    pid: 42,
                    step: "Compile debug tests",
                    started: 1,
                    cpu: 187,
                    memory: 400 * 2 ** 20,
                    processes: 5,
                  },
                  {
                    id: null,
                    seconds: 100,
                    pid: 43,
                    step: "Check formatting",
                    started: 2,
                    cpu: 52,
                    memory: 2 ** 30,
                    processes: 2,
                  },
                ],
              },
            ];
          case "worker_usage":
            return Array.from({ length: 1351 }, (_, i) => ({
              at: 1700000000000 + i * 3000,
              step: i < 900 ? "Build workspace" : "Run unit tests",
              cpu: 128 + 50 * Math.sin(i / 90) + 18 * Math.cos(i / 12),
              memory: Math.round(
                (450 + 100 * Math.sin(i / 180) + i / 5) * 2 ** 20,
              ),
            }));
          case "performance_history":
            return [
              {
                id: runner.id,
                start: 1700000000,
                trace: { pid: 99, started: 1700000000 },
                seconds: 4050,
                outcome: "Failed",
              },
            ];
          case "update_status":
            return { version: "1.2.3", newer: true, installable: true };
          case "install_update":
            m.update = args.version;
            args.progress.onmessage("Downloading…");
            throw Error("Mock download failed");
          default:
            return (
              {
                auth_status: "demo",
                get_settings: { dev_releases: false },
                machine_labels: ["self-hosted", "Linux", "X64"],
                platform_name: "linux",
                app_version: "1.0.1",
                list_repositories: ["a/b", "c/d"],
              }[cmd] ?? null
            );
        }
      },
    };
  }, diagnostic);
  await p.goto(server.resolvedUrls.local[0]);
  const btn = (name) => p.getByRole("button", { name, exact: true });
  const text = (label) => p.getByText(label, { exact: true });
  const checkRunLink = async () => {
    await p.evaluate(() => {
      window.model.openedRun = null;
    });
    const link = btn("Open Engine checks #782 in GitHub");
    await link.click();
    assert.equal(await link.innerText(), "#782");
    assert.equal(
      await p.evaluate(() => window.model.openedRun),
      "https://github.com/a/b/actions/runs/9876543210",
    );
  };
  const model = () => p.evaluate(() => window.model);
  await p.getByText(/GitHub online · No active job/).waitFor();
  await text("1 of 1 running · 1 incomplete").waitFor();
  assert.equal((await model()).logs.length, 0);
  assert.equal(
    await p.evaluate(() =>
      performance
        .getEntriesByType("resource")
        .some((r) => r.name.includes("/console-")),
    ),
    false,
  );
  await btn("Pause all runners").click();
  await p.getByLabel("Pause for").selectOption("15");
  await btn("Pause runners").click();
  await text("All runners paused").waitFor();
  await btn("Resume all runners").waitFor();
  await p.setViewportSize({ width: 900, height: 620 });
  assert.ok(await p.evaluate(() => document.body.scrollWidth <= innerWidth));
  await btn("Resume now").click();
  await btn("Pause all runners").waitFor();
  await p.setViewportSize({ width: 1250, height: 820 });
  await btn("Add").click();
  await btn("Add label docker").waitFor();
  await p.locator("summary").filter({ hasText: "Workflow sources" }).click();
  await text("ci.yml#4 · build ↗").click();
  assert.equal((await model()).source.sha, "a".repeat(40));
  await text("Recent job labels").click();
  await btn("Load recent jobs").click();
  await p.getByText(/Release · main/).waitFor();
  await btn("Add label docker").click();
  assert.ok(await btn("Confirm label").isDisabled());
  assert.equal((await model()).labels.length, 0);
  await p.getByRole("checkbox", { name: /I trust/ }).check();
  await btn("Confirm label").click();
  await p.waitForFunction(() => window.model.labels.length === 1);
  assert.equal((await model()).labels[0].identity, "first:41");
  await btn("Done").click();
  await btn("Storage").click();
  await p.getByText(/Files retained for recovery/).waitFor();
  assert.ok(await btn("Clean workspace").isDisabled());
  await text("Shared build cache").click();
  assert.ok(await btn("Save cache settings").isDisabled());
  await btn("Enable hook").click();
  await btn("Disable hook").click();
  await btn("Enable hook").waitFor();
  await p.getByLabel("Cleanup policy").selectOption("inactive");
  await btn("Save policy").click();
  await text("Policy saved").waitFor();
  assert.deepEqual((await model()).policy.value, { inactive: 24 });
  assert.equal((await model()).policy.expected, "first:41");
  await btn("Close storage").click();
  assert.equal((await model()).scans, 1);
  await p.evaluate(() => {
    window.model.active = true;
    window.model.runner.jobs++;
  });
  await p.getByText(/GitHub online · Job active/).waitFor();
  await btn("Stop").click();
  await btn("Check again").click();
  await p.waitForFunction(() => window.model.actions.length === 2);
  assert.equal(await btn("Stop anyway").count(), 0);
  await btn("Keep running").click();
  await p.evaluate(() => {
    window.model.runner.current_job = "Build";
  });
  const runningIcon = p.locator(".rd-glyph-working").first();
  await runningIcon.waitFor();
  await btn("Queue").click();
  const queueIcon = p.locator(".step-icon-live").first();
  await queueIcon.waitFor();
  for (const icon of [runningIcon, queueIcon]) {
    const transform = await icon.evaluate(
      (el) => window.getComputedStyle(el).transform,
    );
    await p.waitForFunction(
      ([el, before]) => window.getComputedStyle(el).transform !== before,
      [await icon.elementHandle(), transform],
    );
  }
  await p.emulateMedia({ reducedMotion: "reduce" });
  for (const icon of [runningIcon, queueIcon]) {
    assert.equal(await icon.evaluate((el) => el.getAnimations().length), 0);
  }
  await p.emulateMedia({ reducedMotion: "no-preference" });
  await runningIcon.click();
  await p.evaluate(() => {
    window.model.runner.current_job = null;
    window.model.active = false;
    window.model.runner.running = false;
  });
  await p.getByText(/GitHub offline · No active job/).waitFor();
  await btn("Storage").click();
  await text("Shared build cache").click();
  await p.getByLabel("Share Cargo home and npm cache").check();
  await p.getByLabel(/Share Rust compiler/).check();
  await btn("Save cache settings").click();
  await text("Saved. Changes apply on the next start.").waitFor();
  assert.equal((await model()).cache.compiler, true);
  assert.equal((await model()).cache.dependencies, true);
  await btn("Clean workspace").click();
  assert.equal((await model()).cleaned, undefined);
  await btn("Permanently delete workspace").click();
  await text("Workspace cleared.").waitFor();
  assert.equal((await model()).cleaned.expected, "first:41");
  await btn("Close storage").click();

  const cdp = await p.context().newCDPSession(p);
  const heap = async () => {
    await cdp.send("HeapProfiler.collectGarbage");
    const { usedSize } = await cdp.send("Runtime.getHeapUsage");
    return +(usedSize / 2 ** 20).toFixed(2);
  };
  const start = await heap();
  await btn("Runner output").click();
  await p.waitForFunction(() =>
    window.model.logs.some((a) => a.offsets.runner?.file === "file1"),
  );
  await btn("Older sources").click();
  await p.waitForFunction(() => window.model.logs.some((a) => a.archive === 1));
  await btn("Back to live").click();
  await p.waitForFunction(() => window.model.outputs >= 2);
  await p
    .locator(".xterm-rows")
    .getByText(/Latest output/)
    .waitFor();
  await p.evaluate(() => {
    window.model.runner.identity = "replacement:72";
  });
  await btn("Runner output").filter({ visible: true }).waitFor();
  await p.locator(".xterm").waitFor({ state: "detached" });
  await btn("Runner output").click();
  await p.waitForFunction(() =>
    window.model.logs.some((a) => a.identity === "replacement:72"),
  );
  assert.deepEqual(
    (await model()).logs.find((a) => a.identity === "replacement:72").offsets,
    {},
  );
  const open = await heap();
  await btn("History").click();
  // Terminal teardown must release window listeners as well as the DOM.
  // A small leak per visit can take hundreds of switches to show up in heap size.
  const samples = [];
  const soak = argv.includes("--soak");
  const visits = soak ? 300 : 6;
  for (let i = 1; i <= visits; i++) {
    const count = (await model()).outputs;
    await btn("Runner output").click();
    await p.waitForFunction((n) => window.model.outputs > n, count);
    await p
      .locator(".xterm-rows")
      .getByText(/Runner diagnostic/)
      .first()
      .waitFor();
    if (i === 1) {
      const rows = p.locator(".xterm-rows");
      await rows.getByText(/Latest output/).waitFor();
      await btn("Copy").click();
      const copied = await p.evaluate(() => {
        const value = window.model.copied;
        delete window.model.copied;
        return value;
      });
      assert.equal(copied?.replaceAll("\r\n", "\n"), diagnostic);
      await p.locator(".xterm-screen").hover();
      // Wheel deltas vary by platform. Drag the scrollbar across its track.
      const track = p.locator(".xterm .scrollbar.vertical");
      const bounds = await track.boundingBox();
      assert.ok(bounds);
      await track.locator(".slider").hover();
      await p.mouse.down();
      const x = bounds.x + bounds.width / 2;
      await p.mouse.move(x, bounds.y);
      await rows.getByText(/First line of scrollback/).waitFor();
      await p.mouse.move(x, bounds.y + bounds.height);
      await p.mouse.up();
      await rows.getByText(/Latest output/).waitFor();
    }
    await btn("History").click();
    await p.locator(".xterm").waitFor({ state: "detached" });
    if (!soak || i === 1 || i % 20 === 0) {
      const mib = await heap();
      const { jsEventListeners, nodes } = await cdp.send(
        "Memory.getDOMCounters",
      );
      samples.push({ visit: i, mib, listeners: jsEventListeners, nodes });
    }
  }
  console.log("Chrome JS heap in MiB after garbage collection", {
    start,
    open,
    samples,
  });
  const first = samples[0];
  const last = samples.at(-1);
  assert.ok(
    last.mib - first.mib < 8,
    "large retained heap after closing output repeatedly",
  );
  assert.ok(
    last.listeners - first.listeners <= 4,
    "terminal event listeners accumulated after disposal",
  );
  assert.ok(
    last.nodes - first.nodes <= 50,
    "terminal DOM nodes accumulated after disposal",
  );
  await btn("Performance").click();
  await text("87%").waitFor();
  await text("187%").waitFor();
  await text("400 MiB").waitFor();
  const hostChart = p.locator(".perf > .perf-cards .cpu svg");
  await hostChart.focus();
  const tooltip = p.getByRole("tooltip");
  await tooltip.getByText("Compile debug tests").waitFor();
  await tooltip.getByText("Check formatting").waitFor();
  await hostChart.press("Escape");
  await tooltip.waitFor({ state: "hidden" });
  await btn("Charts for a/b/build, PID 42").click();
  await btn("Charts for Unmapped worker, PID 43").click();
  assert.equal(await p.locator(".workers svg").count(), 4);
  await p.getByRole("button", { name: /Balanced/ }).click();
  await p.getByRole("button", { name: /Balanced/, pressed: true }).waitFor();
  await checkRunLink();
  await text("feature/queue").waitFor();
  await btn("Do next on beta").click();
  await text("1. beta").waitFor();
  await btn("Do next on alpha").waitFor();
  await text("Manual tuning guide").click();
  await text("1h 7m").waitFor();
  await btn("Recorded charts for a/b/build, PID 99").click();
  const saved = p
    .locator("tbody")
    .filter({ has: btn("Recorded charts for a/b/build, PID 99") });
  await saved.getByText("01:07:30").first().waitFor();
  const memoryPlot = saved.locator(".memory svg");
  await memoryPlot.hover();
  await tooltip.getByText("Build workspace").waitFor();
  assert.equal(await saved.locator(".sample-marker").count(), 2);
  await memoryPlot.focus();
  await memoryPlot.press("End");
  await tooltip.getByText("Run unit tests").waitFor();
  await memoryPlot.press("Home");
  await tooltip.getByText("146.00%").waitFor();
  await tooltip.getByText("450.00 MiB").waitFor();
  await memoryPlot.press("Escape");
  await saved.getByRole("button", { name: "10 min" }).click();
  await saved.getByRole("slider").waitFor();
  await text("CARGO_BUILD_JOBS=2").waitFor();
  await p.getByLabel("Machine", { exact: false }).selectOption("dedicated");
  await text("CARGO_BUILD_JOBS=3").waitFor();
  await p.setViewportSize({ width: 900, height: 620 });
  assert.ok(
    await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
  );
  await p.getByLabel("Job target").selectOption("2");
  await btn("Queue").click();
  await checkRunLink();
  await text("feature/queue").waitFor();
  await text("1. beta").waitFor();
  await btn("Do next on alpha").click();
  await text("1. alpha").waitFor();
  await p.getByTitle("Open repository page").first().click();
  await btn("Repository settings").click();
  await p
    .getByLabel("Cargo home and npm cache", { exact: true })
    .selectOption("on");
  await p
    .getByLabel("Rust compiler cache (sccache)", { exact: true })
    .selectOption("on");
  await p.getByLabel("Compiler limit").waitFor();
  await btn("Close repository settings").click();
  await text("2. beta").waitFor();
  assert.equal(await text("1. alpha").count(), 0);
  await checkRunLink();
  await text("feature/queue").waitFor();
  await btn("Do next on beta").click();
  await text("1. beta").waitFor();
  await btn("Performance").click();
  await text("1. beta").waitFor();
  await p.getByRole("button", { name: /Balanced/, pressed: true }).waitFor();
  await text("Manual tuning guide").click();
  assert.equal(await p.getByLabel("Job target").inputValue(), "2");
  assert.equal(await p.getByLabel("Machine").inputValue(), "dedicated");
  await btn("New runner").click();
  const search = p.getByRole("searchbox", { name: "Repository" });
  await search.fill("c/d");
  await p.locator(".rd-pick-row").first().click();
  const input = p.getByPlaceholder("Add a label");
  await input.fill("gpu,Gpu,cpu");
  await input.press("Enter");
  await btn("Remove label gpu").waitFor();
  await input.press("Backspace");
  assert.equal(await btn("Remove label cpu").count(), 0);
  await btn("Change repository").click();
  assert.equal(await btn("Remove label gpu").count(), 0);
  assert.ok(await search.evaluate((el) => document.activeElement === el));
  await search.fill("a/b");
  await search.press("Enter");
  await btn("Change repository").waitFor();
  const name = p.getByLabel("Runner name", { exact: true });
  for (const invalid of [".", "..", "bad/name", "a".repeat(65)]) {
    await name.fill(invalid);
    assert.ok(await btn("Register runner").isDisabled());
  }
  await name.fill("runner-1");
  await input.fill("bad/label");
  assert.ok(await btn("Register runner").isDisabled());
  await input.fill("build");
  assert.ok(await btn("Register runner").isEnabled());
  await btn("Cancel").click();
  await btn("Settings").click();
  await btn("Install sccache").click();
  await text("/managed/sccache").waitFor();
  await p.getByLabel("Cleanup policy").selectOption("limit");
  await btn("Save policy").click();
  await text("Policy saved").waitFor();
  assert.deepEqual((await model()).policy, {
    id: null,
    expected: null,
    value: { limit: 10 },
  });
  await p
    .getByText(/Runners and active jobs keep running while RunnerDeck restarts/)
    .waitFor();
  await btn("Update and restart").click();
  await p.getByText(/Mock download failed/).waitFor();
  assert.equal((await model()).update, "1.2.3");
  assert.deepEqual(errors, []);
  console.log("Production UI checks passed");
} finally {
  await browser?.close();
  await server.close();
}
