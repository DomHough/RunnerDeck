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
import { BuildCache } from "../src/build-cache";
import { useUpdates } from "../src/updates";
import { useWorkflows } from "../src/labels";
import { Session, createSession } from "../src/session";
import { useOutput } from "../src/job";
import {
  heldBehind,
  QueueClock,
  QueueRow,
  useQueue,
  sortQueue,
} from "../src/queue";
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
      case "sync_labels":
        return {
          status: runners[0]?.running ? "online" : "offline",
          busy: false,
        };
      case "runner_action":
        return warning;
      case "workflow_sources":
        return { branch: "main", sha: "123", files: {}, warnings: [] };
      case "background_recovery":
        return false;
      case "platform_name":
        return "macos";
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
    fireEvent.click(screen.getByText(busy ? "Check again" : "Stop anyway"));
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
        present: true,
        detached: [],
        last_attempt: null,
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
it("coalesces workflow reads and isolates the cache by account", async () => {
  const a = createSession("a"),
    b = createSession("b");
  const { requestScan } = await import("../src/workflow-scan");
  const first = requestScan(a, "a/b");
  expect(requestScan(a, "a/b")).toBe(first);
  await first;
  await requestScan(a, "a/b");
  await requestScan(b, "a/b");
  expect(
    call.mock.calls
      .filter(([c]) => c === "workflow_sources")
      .map(([, args]) => (args as { known: string | null }).known),
  ).toEqual([null, "123", null]);
  for (let i = 0; i < 9; i++) await requestScan(a, "a/" + i);
  expect(a.workflows.size).toBe(8);
  expect(b.workflows.size).toBe(1);
});
it("pauses hidden snapshots and wakes immediately with the new job status", async () => {
  const base = call.getMockImplementation()!;
  call.mockImplementation(async (c, args) =>
    c === "sync_labels"
      ? { status: "online", busy: !!runners[0]?.jobs }
      : base(c, args),
  );
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  try {
    runners = [
      runner,
      {
        ...runner,
        registered: false,
        id: "a/b/two",
        name: "two",
        identity: "def:partial",
      },
    ];
    render(<App />);
    await tick();
    expect(screen.getByText(/1 of 1 running · 1 incomplete/)).toBeTruthy();
    expect(screen.getByText(/No active job/)).toBeTruthy();
    hidden.mockReturnValue(true);
    fireEvent(document, new Event("visibilitychange"));
    const count = call.mock.calls.length;
    runners = [{ ...runner, jobs: 1 }];
    await tick(70000);
    expect(call.mock.calls.length).toBe(count);
    hidden.mockReturnValue(false);
    fireEvent(document, new Event("visibilitychange"));
    await tick();
    expect(screen.getByText(/Job active/)).toBeTruthy();
    expect(screen.queryByText(/No active job/)).toBeNull();
  } finally {
    hidden.mockRestore();
  }
});
it("expires a verified idle state while a later check is pending", async () => {
  const base = call.getMockImplementation()!;
  let reads = 0;
  const pending = deferred();
  call.mockImplementation(async (c, args) =>
    c === "sync_labels" && reads++ > 0 ? pending.promise : base(c, args),
  );
  render(<App />);
  await tick();
  expect(screen.getByText(/No active job/)).toBeTruthy();
  await tick(45001);
  expect(screen.queryByText(/No active job/)).toBeNull();
  pending.resolve({ status: "online", busy: true });
  await tick();
  expect(screen.getByText(/Job active/)).toBeTruthy();
});

it("keeps identical job records and updates the history day after midnight", async () => {
  const when = new Date(2026, 11, 28, 23, 59, 50);
  vi.setSystemTime(when);
  const job = {
    at: when.toISOString(),
    name: "same build",
    result: "Succeeded",
    started: null,
    link: null,
  };
  runners = [
    {
      ...runner,
      jobs: 3,
      recent: [{ ...job, at: "invalid" }, job, job],
    },
  ];
  render(<App />);
  await tick();
  const rows = () => document.querySelectorAll(".step.past");
  expect(rows()).toHaveLength(3);
  expect(screen.getByText("Unknown date")).toBeTruthy();
  expect(screen.getByText("Today")).toBeTruthy();
  await tick(30001);
  expect(screen.getByText("Yesterday")).toBeTruthy();
  expect(rows()).toHaveLength(3);
});

it("reuses history briefly and releases it on timeout, hide or new jobs", async () => {
  const job = {
    at: "2026-12-29T07:00:00Z",
    name: "first build",
    result: "Succeeded",
    started: null,
    link: null,
  };
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const history = () => fireEvent.click(screen.getByText("History"));
  const output = () => fireEvent.click(screen.getByText("Runner output"));
  const row = () => document.querySelector(".step.past");
  try {
    runners = [{ ...runner, recent: [job], jobs: 1 }];
    render(<App />);
    await tick();
    history();
    const first = row();
    expect(first).toBeTruthy();
    output();
    await tick(1000);
    expect(row()?.closest("[hidden]")).toBeTruthy();
    history();
    expect(row()).toBe(first);
    expect(row()?.closest("[hidden]")).toBeNull();
    output();
    await tick(4999);
    expect(row()).toBe(first);
    await tick(1);
    expect(row()).toBeNull();
    history();
    output();
    hidden.mockReturnValue(true);
    fireEvent(document, new Event("visibilitychange"));
    expect(row()).toBeNull();
    hidden.mockReturnValue(false);
    fireEvent(document, new Event("visibilitychange"));
    await tick();
    expect(row()).toBeNull();
    history();
    output();
    runners = [{ ...runner, recent: [{ ...job, name: "new build" }], jobs: 2 }];
    await tick(2000);
    expect(row()).toBeNull();
    history();
    expect(row()?.textContent).toContain("new build");
  } finally {
    hidden.mockRestore();
  }
});

it("updates only elapsed cells and suspends the queue clock when hidden or idle", async () => {
  const since = new Date(Date.now() - 5000).toISOString();
  const job = {
    repo: "a/b",
    name: "build",
    labels: [],
    since,
    link: { url: "", workflow: "", branch: "", queued: null },
  };
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const Rows = vi.fn(() => (
    <ul>
      <QueueRow
        entry={{ job, say: "waiting", stuck: false }}
        busy={new Map()}
        onOpen={vi.fn()}
      />
    </ul>
  ));
  try {
    const timers = vi.getTimerCount();
    const { rerender } = render(
      <QueueClock>
        <Rows />
      </QueueClock>,
    );
    expect(screen.getByText("5s")).toBeTruthy();
    await tick(3000);
    expect(screen.getByText("8s")).toBeTruthy();
    expect(Rows).toHaveBeenCalledTimes(1);
    hidden.mockReturnValue(true);
    fireEvent(document, new Event("visibilitychange"));
    await tick(5000);
    expect(screen.getByText("8s")).toBeTruthy();
    hidden.mockReturnValue(false);
    fireEvent(document, new Event("visibilitychange"));
    expect(screen.getByText("13s")).toBeTruthy();
    rerender(<QueueClock active={false}>{null}</QueueClock>);
    expect(vi.getTimerCount()).toBe(timers);
  } finally {
    hidden.mockRestore();
  }
});

it("does not restart output polling for identical jobs or redownload completed steps", async () => {
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  const step = {
    name: "test",
    number: 2,
    status: "in_progress",
    conclusion: null,
    started_at: "2026-12-29T07:00:00Z",
    completed_at: null,
  };
  const job = {
    ...step,
    created_at: null,
    html_url: "https://github.com/a/b/actions/runs/11/job/22",
    workflow_name: "build",
    head_branch: "main",
    steps: [step],
  };
  call.mockResolvedValue("result");
  try {
    const { rerender, result } = renderHook(
      ({ status, number }) =>
        useOutput(runner.id, { ...job, status }, { ...step, number }),
      { initialProps: { status: "in_progress", number: 2 } },
    );
    await tick(1000);
    rerender({ status: "in_progress", number: 2 });
    expect(call).toHaveBeenCalledTimes(1);
    await tick(500);
    expect(call).toHaveBeenCalledTimes(2);
    rerender({ status: "completed", number: 2 });
    await tick();
    expect(result.current.text).toBe("result");
    expect(call).toHaveBeenCalledTimes(3);
    hidden.mockReturnValue(true);
    fireEvent(document, new Event("visibilitychange"));
    hidden.mockReturnValue(false);
    fireEvent(document, new Event("visibilitychange"));
    await tick(6000);
    expect(call).toHaveBeenCalledTimes(3);
    rerender({ status: "completed", number: 3 });
    await tick();
    expect(call).toHaveBeenCalledTimes(4);
  } finally {
    hidden.mockRestore();
  }
});

it.each(["Start", "Stop"])(
  "allows %s for a disconnected service",
  async (action) => {
    runners = [
      { ...runner, service: true, running: false, disconnected: true },
    ];
    render(<App />);
    await tick();
    expect(screen.getAllByText("Disconnected").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("button", { name: action }));
    await tick();
    expect(call).toHaveBeenCalledWith(
      "runner_action",
      expect.objectContaining({ action: action.toLowerCase() }),
    );
  },
);

it("opts into recovery after quitting from macOS settings", async () => {
  render(<App />);
  await tick();
  fireEvent.click(screen.getByLabelText("Settings"));
  await tick();
  const toggle = screen.getByRole("switch", {
    name: "Recover runners when RunnerDeck is closed",
  });
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  call.mockResolvedValueOnce(true);
  fireEvent.click(toggle);
  await tick();
  expect(call).toHaveBeenCalledWith("background_recovery", { enabled: true });
  expect(toggle.getAttribute("aria-checked")).toBe("true");
});

it("installs sccache from Settings without reconfiguring running runners", async () => {
  render(<App />);
  await tick();
  fireEvent.click(screen.getByLabelText("Settings"));
  await tick();
  expect(call).toHaveBeenCalledWith("sccache_tool", { install: false });
  call.mockResolvedValueOnce("/managed/sccache");
  fireEvent.click(screen.getByText("Install sccache"));
  await tick();
  expect(call).toHaveBeenCalledWith("sccache_tool", { install: true });
  expect(screen.getByText("/managed/sccache")).toBeTruthy();
  expect(call.mock.calls.some(([name]) => name === "build_cache")).toBe(false);
});

it("shows the running runner blocking a repository cache update", async () => {
  const answer = call.getMockImplementation()!;
  call.mockImplementation(async (name, args) =>
    name === "build_cache"
      ? { available: true, dependencies: false, compiler: false, limit: 10 }
      : answer(name, args),
  );
  render(<App />);
  await tick();
  fireEvent.click(screen.getByTitle("Open repository page"));
  await tick();
  fireEvent.click(screen.getByRole("button", { name: "Repository settings" }));
  await tick();
  expect(screen.getByText(/applying changes: one/)).toBeTruthy();
  expect(
    (
      screen.getByRole("button", {
        name: "Apply to all runners",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
});

it("applies both cache choices to the displayed repository after resolving mixed settings", async () => {
  runners = [
    { ...runner, running: false },
    {
      ...runner,
      name: "two",
      id: "a/b/two",
      identity: "def:43",
      running: false,
    },
    { ...runner, repo: "a/c", id: "a/c/three", name: "three" },
  ];
  const answer = call.getMockImplementation()!;
  call.mockImplementation(async (name, args) => {
    if (name !== "build_cache") return answer(name, args);
    const { id, request } = args as { id: string; request: { action: string } };
    const saved = request.action === "save";
    return {
      available: true,
      dependencies: saved || id === runner.id,
      compiler: saved,
      limit: 10,
      configured: 2,
    };
  });
  render(<App />);
  await tick();
  fireEvent.click(screen.getAllByTitle("Open repository page")[0]!);
  await tick();
  fireEvent.click(screen.getByRole("button", { name: "Repository settings" }));
  await tick();
  expect(screen.getByText("Enabled on 1 of 2")).toBeTruthy();
  const apply = screen.getByRole("button", {
    name: "Apply to all runners",
  }) as HTMLButtonElement;
  expect(apply.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText("Cargo home and npm cache"), {
    target: { value: "on" },
  });
  fireEvent.change(screen.getByLabelText("Rust compiler cache (sccache)"), {
    target: { value: "on" },
  });
  fireEvent.click(apply);
  await tick();
  expect(call).toHaveBeenCalledWith("build_cache", {
    id: runner.id,
    expected: runner.identity,
    request: {
      action: "save",
      dependencies: true,
      compiler: true,
      limit: 10,
      repository: { "a/b/one": "abc:42", "a/b/two": "def:43" },
    },
  });
  expect(screen.getByText(/Saved for 2 runners/)).toBeTruthy();
});

it("offers verified installation and enables the compiler across a repository only on request", async () => {
  const cache = {
    dependencies: false,
    compiler: false,
    available: false,
    limit: 10,
    path: "/cache",
  };
  call.mockResolvedValue(cache);
  render(<BuildCache runner={{ ...runner, running: false }} size={String} />);
  const details = screen.getByText("Shared build cache").closest("details")!;
  details.open = true;
  fireEvent(details, new Event("toggle"));
  await tick();
  fireEvent.click(screen.getByLabelText(/Share Rust compiler/));
  const all = screen.getByLabelText(/Enable compiler caching for all/);
  expect((all as HTMLInputElement).checked).toBe(false);
  fireEvent.click(all);
  call.mockRejectedValueOnce("Stop peer first");
  fireEvent.click(screen.getByText("Install sccache and enable"));
  await tick();
  expect(screen.getByText("Stop peer first")).toBeTruthy();
  call.mockResolvedValueOnce({
    ...cache,
    available: true,
    compiler: true,
    configured: 4,
  });
  fireEvent.click(screen.getByText("Install sccache and enable"));
  await tick();
  expect(call).toHaveBeenLastCalledWith("build_cache", {
    id: runner.id,
    expected: runner.identity,
    request: {
      action: "save",
      compiler: true,
      dependencies: false,
      repository: true,
      limit: 10,
    },
  });
  expect(screen.getByText(/enabled for 4 runners/)).toBeTruthy();
  expect((all as HTMLInputElement).checked).toBe(false);
  expect(screen.getByText("Save cache settings")).toBeTruthy();
});

it("opts a stopped runner into shared caching and confirms repository cleanup", async () => {
  const cache = {
    dependencies: false,
    compiler: false,
    available: true,
    limit: 10,
    path: "/cache",
    bytes: null,
    stats: null,
  };
  call.mockResolvedValue(cache);
  render(<BuildCache runner={{ ...runner, running: false }} size={String} />);
  const details = screen.getByText("Shared build cache").closest("details")!;
  details.open = true;
  fireEvent(details, new Event("toggle"));
  await tick();
  fireEvent.click(screen.getByLabelText("Share Cargo home and npm cache"));
  fireEvent.click(screen.getByLabelText(/Share Rust compiler/));
  fireEvent.change(screen.getByLabelText(/Compiler limit/), {
    target: { value: "4" },
  });
  fireEvent.click(screen.getByText("Save cache settings"));
  await tick();
  const target = { id: runner.id, expected: runner.identity };
  expect(call).toHaveBeenCalledWith("build_cache", {
    ...target,
    request: { action: "save", dependencies: true, compiler: true, limit: 4 },
  });
  call.mockResolvedValueOnce({
    ...cache,
    bytes: 1024,
    stats: { hits: 3, misses: 1 },
  });
  fireEvent.click(screen.getByText("Measure shared cache"));
  await tick();
  expect(screen.getByText(/75% hits/)).toBeTruthy();
  fireEvent.click(screen.getByText("Clear shared cache"));
  const clear = { ...target, request: { action: "clear" } };
  expect(call).not.toHaveBeenCalledWith("build_cache", clear);
  fireEvent.click(screen.getByText("Confirm clear"));
  await tick();
  expect(call).toHaveBeenCalledWith("build_cache", clear);
});

it("folds runner groups while keeping repositories and search available", async () => {
  runners.push({ ...runner, id: "a/c/two", repo: "a/c", name: "two" });
  render(<App />);
  await tick();
  const nav = screen.getByRole("navigation", { name: "Runners" });
  fireEvent.click(screen.getByText("Collapse all runners"));
  expect(nav.textContent).toBe("a/ba/c");
  fireEvent.click(screen.getByLabelText("Expand runners for a/b"));
  expect(nav.textContent).toContain("one");
  expect(nav.textContent).not.toContain("two");
  fireEvent.change(screen.getByPlaceholderText("Find a runner"), {
    target: { value: "two" },
  });
  expect(nav.textContent).toContain("two");
  fireEvent.change(screen.getByPlaceholderText("Find a runner"), {
    target: { value: "" },
  });
  expect(nav.textContent).not.toContain("two");
});

it("pages and folds the global and repository queues", async () => {
  const answer = call.getMockImplementation()!;
  const held = Array.from({ length: 111 }, (_, i) => ({
    repo: "a/b",
    name: `Deploy #${i}`,
    since: null,
    place: {},
    link: {
      url: `https://github.com/a/b/actions/runs/${i}`,
      workflow: "",
      branch: "main",
    },
  }));
  call.mockImplementation(async (command, args) =>
    command === "job_queue"
      ? { jobs: [], held, requests: 1, failed: [] }
      : answer(command, args),
  );
  render(<App />);
  await tick();
  fireEvent.click(screen.getByText("111 waiting"));
  for (const title of ["Held by their workflow", "Queue"]) {
    if (title === "Queue") {
      fireEvent.click(screen.getByTitle("Open repository page"));
      await tick();
    }
    expect(screen.getByText("1–10 of 111")).toBeTruthy();
    expect(screen.queryByText("Deploy #10")).toBeNull();
    fireEvent.click(screen.getByLabelText("Next page of " + title));
    expect(screen.getByText("Deploy #10")).toBeTruthy();
    const toggle = screen.getByRole("button", { name: title + " 111" });
    fireEvent.click(toggle);
    expect(screen.queryByText("Deploy #10")).toBeNull();
    fireEvent.click(toggle);
    expect(screen.getByText("11–20 of 111")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Previous page of " + title));
    expect(screen.getByText("Deploy #0")).toBeTruthy();
  }
});

it("confirms a change to ephemeral registration for a stopped runner", async () => {
  runners = [{ ...runner, running: false }];
  render(<App />);
  await tick();
  const option = screen.getByRole("button", { name: "Re-register each job" });
  fireEvent.click(option);
  expect(screen.getByRole("dialog").textContent).toContain(
    "ongoing admin access",
  );
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(call.mock.calls.some(([cmd]) => cmd === "runner_action")).toBe(false);
  fireEvent.click(option);
  fireEvent.click(screen.getByRole("button", { name: "Save preference" }));
  await tick();
  expect(call).toHaveBeenCalledWith(
    "runner_action",
    expect.objectContaining({
      id: runner.id,
      identity: runner.identity,
      action: "ephemeral",
    }),
  );
});
it("keeps the ephemeral choice across a batch", async () => {
  const { result } = renderHook(() => useInstalls(async () => {}, vi.fn()));
  act(() =>
    result.current.add({
      repo: "a/b",
      names: ["first", "second"],
      ephemeral: true,
      service: false,
      labels: "build",
    }),
  );
  await tick();
  const calls = call.mock.calls.filter(([cmd]) => cmd === "register_runner");
  expect(calls).toHaveLength(2);
  for (const [, args] of calls)
    expect(args).toMatchObject({ input: { ephemeral: true } });
});

it("filters shared local positions by repo, even for identical runner names", async () => {
  const answer = call.getMockImplementation()!;
  const tasks = [null, "c/d", "A/B"].map((repo, slot) => ({
    repo,
    slot,
    ticket: "ticket-" + slot,
    runner: "one",
    threads: 0,
    wait: slot,
  }));
  call.mockImplementation(async (command, args) => {
    if (command !== "resource_manager") return answer(command, args);
    if (args && "next" in args && args.next === "ticket-2")
      tasks.unshift(...tasks.splice(2, 1));
    return { tasks: [...tasks], profile: "balanced", history: [] };
  });
  render(<App />);
  await tick();
  fireEvent.click(screen.getByTitle("Open repository page"));
  await tick();
  expect(screen.queryByText("1. one")).toBeNull();
  expect(screen.queryByText("2. one")).toBeNull();
  expect(screen.getByText("3. one")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Do next on one" }));
  await tick();
  expect(call).toHaveBeenCalledWith("resource_manager", { next: "ticket-2" });
  expect(screen.getByText("1. one")).toBeTruthy();
  fireEvent.click(screen.getByText("Queue", { selector: "button.nav span" }));
  await tick();
  expect(screen.getByText("3. one")).toBeTruthy();
  expect(screen.getByText("2. one")).toBeTruthy();
});
