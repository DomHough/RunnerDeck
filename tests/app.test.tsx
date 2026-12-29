// @vitest-environment jsdom
import { beforeEach, afterEach, it, expect, vi } from "vitest";
import {
  render,
  renderHook,
  act,
  cleanup,
  fireEvent,
  screen,
} from "@testing-library/react";
import { invoke, type Runner } from "../src/api";
import { App } from "../src/app";
import { useUpdates } from "../src/updates";
import { useWorkflows } from "../src/labels";
import { Session, createSession } from "../src/session";
import { heldBehind, useQueue, sortQueue } from "../src/queue";
import { useInstalls } from "../src/installs";
import { copyNames } from "../src/new-runner";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), Channel: class {} }));
vi.mock("../src/theme", () => ({
  useTheme: () => ({ choice: "system", theme: "dark" }),
}));
vi.mock("../src/console", () => ({ Console: () => null }));
const call = vi.mocked(invoke);
const runner: Runner = {
  identity: "abc:42",
  id: "a/b/one",
  name: "one",
  repo: "a/b",
  registered: true,
  running: true,
  service: false,
  labels: "",
  jobs: 0,
  recent: [],
  current_job: null,
  current_link: null,
  current_started: null,
  path: "/one",
};
let runners: Runner[];
let warning: unknown;
beforeEach(() => {
  vi.useFakeTimers();
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
  runners = [runner];
  warning = null;
  call.mockReset().mockImplementation(async (command) => {
    switch (command) {
      case "snapshot":
        return { issues: [], root: "/", runners };
      case "auth_status":
        return "me";
      case "runner_action":
        return warning;
      case "workflow_requirements":
      case "machine_labels":
        return [];
      case "job_queue":
        return { jobs: [], held: [], requests: 1, failed: [] };
      default:
        return null;
    }
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
const tick = async (ms = 0) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
it.each([true, false])(
  "clears a typed confirmation on replacement (gap %s)",
  async (gap) => {
    render(<App />);
    await tick();
    fireEvent.click(screen.getByText("Remove"));
    fireEvent.change(screen.getByLabelText(/Type one/), {
      target: { value: "one" },
    });
    expect(screen.getByText("Remove runner").closest("button")?.disabled).toBe(
      false,
    );
    if (gap) {
      runners = [];
      await tick(2000);
    }
    runners = [{ ...runner, identity: "def:43" }];
    await tick(2000);
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByText("Remove"));
    expect(screen.getByText("Remove runner").closest("button")?.disabled).toBe(
      true,
    );
    expect(call.mock.calls.some(([c]) => c === "runner_action")).toBe(false);
  },
);
it.each([true, null])(
  "requires a second decision after preflight reports busy=%s",
  async (busy) => {
    render(<App />);
    await tick();
    const risk = { job: null, started: null, busy };
    warning = risk;
    fireEvent.click(screen.getByText("Stop"));
    await tick();
    expect(call).toHaveBeenCalledWith("runner_action", {
      id: runner.id,
      identity: runner.identity,
      action: "stop",
      accepted: undefined,
    });
    warning = null;
    fireEvent.click(screen.getByText("Stop anyway"));
    await tick();
    expect(call).toHaveBeenCalledWith("runner_action", {
      id: runner.id,
      identity: runner.identity,
      action: "stop",
      accepted: risk,
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  },
);
function deferred() {
  let resolve!: (value: unknown) => void;
  const promise = new Promise((r) => {
    resolve = r;
  });
  return { promise, resolve };
}
it.each([true, false])(
  "waits for preferences and ignores obsolete checks (old first %s)",
  async (oldFirst) => {
    const prefs = deferred(),
      old = deferred(),
      current = deferred();
    call.mockImplementation(async (cmd, args) =>
      cmd === "get_settings"
        ? prefs.promise
        : cmd === "update_status"
          ? (args && "dev" in args && args.dev ? old : current).promise
          : null,
    );
    const { result } = renderHook(() => useUpdates(true));
    expect(call).toHaveBeenCalledTimes(1);
    prefs.resolve({ dev_releases: true });
    await tick();
    expect(call).toHaveBeenCalledWith("update_status", { dev: true });
    await act(() => result.current.setDev(false));
    expect(call).toHaveBeenCalledWith("update_status", { dev: false });
    if (oldFirst) {
      old.resolve({ version: "dev" });
      await tick();
      expect(result.current.checking).toBe(true);
    }
    current.resolve({ version: "stable" });
    await tick();
    old.resolve({ version: "dev" });
    await tick();
    expect(result.current.release?.version).toBe("stable");
  },
);
it("refreshes an open workflow page, signals stale results and retries", async () => {
  const session = createSession("a");
  const { result } = renderHook(() => useWorkflows("a/b", true), {
    wrapper: ({ children }) => (
      <Session.Provider value={session}>{children}</Session.Provider>
    ),
  });
  await tick();
  expect(result.current.items).toEqual([]);
  call.mockRejectedValueOnce("offline");
  await tick(60000);
  expect(result.current.error).toContain("previously loaded");
  act(result.current.retry);
  await tick();
  expect(result.current.error).toBe("");
});
it("shows runs held by their workflow and what they wait behind", async () => {
  const held = (name: string, ahead: number | null, holder: boolean) => ({
    repo: "a/b",
    name,
    link: {
      url: `https://github.com/a/b/actions/runs/${name.length}`,
      workflow: "",
      branch: "main",
      queued: null,
    },
    since: null,
    place: { ahead, holder: holder ? { run: 7, name: "Deploy #41" } : null },
  });
  const url = "https://github.com/a/b/actions/runs/7/job/9";
  const link = { url, workflow: "Deploy", branch: "main", queued: null };
  const working = { ...runner, current_job: "deploy", current_link: link };
  expect(heldBehind(held("x", 2, true), [working])).toBe(
    "2 runs ahead. Deploy #41 is running on one",
  );
  // A run on another computer, whose number only starts the same.
  const other = { ...link, url: url.replace("/7/", "/77/") };
  expect(
    heldBehind(held("x", 1, true), [{ ...working, current_link: other }]),
  ).toBe("Deploy #41 is running");
  const answer = call.getMockImplementation()!;
  call.mockImplementation(async (command, args) =>
    command === "job_queue"
      ? {
          jobs: [],
          held: [held("Deploy #42", null, false)],
          requests: 1,
          failed: [],
        }
      : answer(command, args),
  );
  render(<App />);
  await tick();
  fireEvent.click(screen.getByText("1 waiting"));
  expect(screen.getByText("Held by their workflow")).toBeTruthy();
  expect(screen.getByText("Waiting for another run to finish")).toBeTruthy();
  expect(screen.queryByText(/Nothing is waiting/)).toBeNull();
  fireEvent.click(screen.getByLabelText("Open Deploy #42 in GitHub"));
  expect(call).toHaveBeenCalledWith("open_job", {
    url: "https://github.com/a/b/actions/runs/10",
  });
  fireEvent.click(screen.getByTitle("Open repository page"));
  await tick();
  expect(screen.getByText("1 held by its workflow")).toBeTruthy();
});
it("never displays an old queue after changing accounts or repositories", async () => {
  const first = createSession("a"),
    second = createSession("b");
  const { result, rerender } = renderHook(
    ({ session, repo }) => useQueue([{ ...runner, repo }], session, true),
    { initialProps: { session: first, repo: "a/b" } },
  );
  await tick();
  expect(result.current.queue?.requests).toBe(1);
  rerender({ session: second, repo: "a/b" });
  expect(result.current.queue).toBeUndefined();
  await tick();
  call.mockRejectedValueOnce("offline");
  rerender({ session: second, repo: "c/d" });
  await tick();
  expect(result.current.queue).toBeUndefined();
  expect(result.current.error).toBe("offline");
});
it("suggests starting the eligible runner in the correct repository", () => {
  const onStart = vi.fn(),
    stopped = { ...runner, running: false };
  const { stuck } = sortQueue(
    [
      {
        name: "build",
        repo: "a/b",
        labels: ["linux"],
        since: null,
        link: { url: "", workflow: "", branch: "", queued: null },
      },
    ],
    {
      machine: ["Linux"],
      runners: [{ ...runner, repo: "other/repo" }, stopped],
      pending: [],
      busy: new Map(),
      onStart,
      onAddLabels: vi.fn(),
    },
  );
  stuck[0]?.fix?.run();
  expect(onStart).toHaveBeenCalledWith(stopped);
  expect(copyNames("one", 2, ["ONE-01"])).toEqual(["one-02", "one-03"]);
});
it.each([true, false])(
  "resumes only its own failed service setup (owned %s)",
  async (owned) => {
    const done = vi.fn();
    const { result } = renderHook(() => useInstalls(async () => {}, done));
    call.mockRejectedValueOnce("start failed");
    act(() => {
      result.current.add({
        repo: "a/b",
        names: ["one"],
        service: true,
        labels: "",
      });
    });
    await tick();
    const args = call.mock.calls[0]?.[1];
    const owner = args && "owner" in args ? args.owner : undefined;
    runners = [
      {
        ...runner,
        identity: owned ? owner + ":42" : "other:42",
        running: false,
        service: true,
      },
    ];
    act(() => result.current.retry(1));
    await tick();
    expect(done).toHaveBeenCalledTimes(owned ? 1 : 0);
    expect(call.mock.calls.filter(([c]) => c === "runner_action")).toHaveLength(
      owned ? 1 : 0,
    );
  },
);
it("keeps other controls and their confirmations independent during a slow stop", async () => {
  runners.push({ ...runner, id: "a/b/two", name: "two", identity: "other:2" });
  render(<App />);
  await tick();
  const stop = deferred();
  call.mockImplementationOnce(async () => stop.promise);
  fireEvent.click(screen.getByLabelText("Stop one"));
  expect(screen.getByLabelText<HTMLButtonElement>("Stop one").disabled).toBe(
    true,
  );
  expect(screen.getByLabelText<HTMLButtonElement>("Stop two").disabled).toBe(
    false,
  );
  warning = { job: "build", started: "now", busy: true };
  fireEvent.click(screen.getByLabelText("Stop two"));
  await tick();
  expect(screen.getByText("Stop a/b/two?")).toBeTruthy();
  stop.resolve(null);
  await tick();
  expect(screen.getByText("Stop a/b/two?")).toBeTruthy();
});

it("configures completion cleanup while online but limits manual cleanup to stopped runners", async () => {
  const base = call.getMockImplementation()!;
  call.mockImplementation(async (command, args) => {
    if (command === "runner_storage")
      return {
        available: 1024,
        builds: 2 ** 30,
        checkout: 0,
        tools: 0,
        logs: 0,
        other: 0,
      };
    if (command === "storage_policy") return ["retain", null];
    if (command === "completion_hook")
      return !!(args as { enabled: boolean }).enabled;
    return base(command, args);
  });
  render(<App />);
  await tick();
  fireEvent.click(screen.getByText("Storage"));
  await tick();
  expect(screen.getByText("1.0 GiB total")).toBeTruthy();
  expect(screen.getByText(/Low disk space/)).toBeTruthy();
  expect(screen.getByText("Clean workspace").closest("button")?.disabled).toBe(
    true,
  );
  fireEvent.change(screen.getByLabelText("Cleanup policy"), {
    target: { value: "after_jobs" },
  });
  fireEvent.click(screen.getByText("Save policy"));
  await tick();
  const target = { id: runner.id, expected: runner.identity };
  expect(call).toHaveBeenCalledWith("save_storage_policy", {
    ...target,
    value: "after_jobs",
  });
  fireEvent.click(screen.getByText("Enable hook"));
  await tick();
  expect(call).toHaveBeenCalledWith("completion_hook", {
    ...target,
    enabled: true,
  });
  expect(screen.getByText("Disable hook")).toBeTruthy();
  runners = [{ ...runner, running: false }];
  await tick(2000);
  fireEvent.click(screen.getByText("Clean workspace"));
  expect(call.mock.calls.some(([c]) => c === "clean_workspace")).toBe(false);
  fireEvent.click(screen.getByText("Permanently delete workspace"));
  await tick();
  expect(call).toHaveBeenCalledWith("clean_workspace", target);
  runners = [{ ...runner, identity: "other:42" }];
  await tick(2000);
  expect(screen.queryByRole("dialog")).toBeNull();
});
