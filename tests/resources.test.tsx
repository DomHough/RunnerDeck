// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { UsageChart } from "../src/UsageChart";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { Performance } from "../src/Performance";
import { invoke } from "@tauri-apps/api/core";
import { ResourceManager } from "../src/ResourceManager";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

it("persists the profile through the native manager and shows queued builds", async () => {
  let profile = "off";
  vi.mocked(invoke).mockImplementation(async (_, args) => {
    if (args && "profile" in args && typeof args.profile === "string")
      profile = args.profile;
    return {
      profile,
      tasks: [{ slot: 0, runner: "build", threads: 0, wait: 7 }],
      history: [],
      hooks: { configured: 1, restart: ["build"], warnings: [] },
    };
  });
  const view = render(<ResourceManager />);
  try {
    const control = await screen.findByRole("button", { name: /Balanced/ });
    fireEvent.click(control);
    await screen.findByRole("button", { name: /Balanced/, pressed: true });
    expect(screen.getByText(/Restart when idle to activate/)).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("resource_manager", {
      profile: "balanced",
    });
    expect(screen.getByText(/Waiting for capacity · 7s/)).toBeTruthy();
    view.unmount();
    render(<ResourceManager />);
    await screen.findByRole("button", { name: /Balanced/, pressed: true });
  } finally {
    cleanup();
  }
});

it("shows managed history alongside the independent manual guide", async () => {
  vi.mocked(invoke).mockImplementation(async (cmd) => {
    switch (cmd) {
      case "performance_snapshot":
        return [
          {
            at: Date.now(),
            cores: 8,
            total: 16 * 2 ** 30,
            memory: 0,
            swap: 0,
            cpu: 0,
            workers: [],
          },
        ];
      case "performance_history":
        return [];
      case "resource_manager":
        return {
          profile: "personal",
          hooks: null,
          tasks: [],
          history: [
            {
              runner: "builder",
              code: 23,
              started: 1700000000,
              seconds: 45,
              threads: 4,
              wait: 5,
              peak: 2 ** 30,
              cpu: 196,
            },
          ],
        };
      default:
        throw Error(cmd);
    }
  });
  try {
    render(<Performance ids={[]} />);
    await screen.findByText("1024 MiB");
    expect(screen.getByText("196%")).toBeTruthy();
    expect(screen.getByText("Manual tuning guide")).toBeTruthy();
    expect(screen.getByText(/builder \/ 23/)).toBeTruthy();
  } finally {
    cleanup();
  }
});

it("breaks the CPU line across polling pauses", () => {
  const points = [
    { at: 3000, cpu: 71, memory: 0 },
    { at: 6000, cpu: 60, memory: 0 },
    { at: 123000, cpu: 45, memory: 0 },
  ];
  const view = render(
    <UsageChart
      points={points}
      metric="cpu"
      maximum={100}
      format={(n) => n + "%"}
    />,
  );
  try {
    expect(screen.getByText("Peak 71%")).toBeTruthy();
    expect(screen.getByText("45%")).toBeTruthy();
    expect(screen.getByRole("img").querySelectorAll("polyline")).toHaveLength(
      2,
    );
  } finally {
    view.unmount();
  }
});

it("restores background history on mount and separates reused worker PIDs", async () => {
  const worker = {
    pid: 42,
    id: "builder",
    seconds: 15,
    processes: 3,
    memory: 200 * 2 ** 20,
  };
  const samples = [90, 220, 150].map((cpu, i) => ({
    at: 3000 * i,
    cores: 8,
    cpu: 60,
    memory: 2 ** 30,
    total: 16 * 2 ** 30,
    swap: 0,
    workers: [{ ...worker, cpu, started: i === 0 ? 1 : 2 }],
  }));
  vi.mocked(invoke).mockImplementation(async (cmd) => {
    if (cmd === "performance_snapshot") return samples;
    if (cmd === "performance_history") return [];
    return { profile: "off", tasks: [], history: [] };
  });
  try {
    render(<Performance ids={["builder"]} />);
    await screen.findByRole("img", {
      name: "CPU over the last 2 minutes, 3 samples",
    });
    const toggles = screen.getAllByRole("button", {
      name: /Charts for builder/,
    });
    expect(toggles).toHaveLength(2);
    fireEvent.click(toggles[0]!);
    expect(screen.getByText("Peak 220%")).toBeTruthy();
    expect(
      screen.getByRole("img", {
        name: "Memory over the last 2 minutes, 2 samples",
      }),
    ).toBeTruthy();
    expect(screen.queryByText("Peak 90%")).toBeNull();
    fireEvent.click(toggles[1]!);
    expect(screen.getByText("Peak 90%")).toBeTruthy();
    expect(screen.getByText(/Last seen/)).toBeTruthy();
  } finally {
    cleanup();
  }
});

it("promotes a waiting job by ticket without changing the profile", async () => {
  const active = {
    slot: 0,
    ticket: "active",
    runner: "running",
    threads: 3,
    seconds: 10,
  };
  const first = {
    slot: 1,
    ticket: "first",
    runner: "one",
    threads: 0,
    wait: 8,
  };
  const second = {
    slot: 2,
    ticket: "second",
    runner: "two",
    threads: 0,
    wait: 3,
  };
  let tasks = [active, first, second];
  vi.mocked(invoke).mockImplementation(async (_, args) => {
    if (args && "next" in args && args.next === "second")
      tasks = [active, second, first];
    return { profile: "personal", tasks, history: [] };
  });
  try {
    render(<ResourceManager />);
    const button = await screen.findByRole("button", {
      name: "Do next on two",
    });
    expect(screen.getAllByText("Do next")).toHaveLength(1);
    fireEvent.click(button);
    await screen.findByText("1. two");
    expect(invoke).toHaveBeenCalledWith("resource_manager", { next: "second" });
    expect(screen.getByRole("button", { name: "Do next on one" })).toBeTruthy();
    expect(screen.getByText("3 slots · 10s running")).toBeTruthy();
  } finally {
    cleanup();
  }
});

it("opens saved full jobs, zooms into an earlier interval and changes machine range", async () => {
  const trace = { pid: 90, started: 100 };
  const points = Array.from({ length: 101 }, (_, i) => ({
    at: 100000 + i * 3000,
    cpu: i === 0 ? 310 : 22,
    memory: 10 * 2 ** 20,
  }));
  vi.mocked(invoke).mockImplementation(async (cmd) => {
    if (cmd === "performance_snapshot")
      return [
        { ...points[100], workers: [], total: 2 ** 30, cores: 8, swap: 0 },
      ];
    if (cmd === "performance_history")
      return [
        { trace, start: 100, id: "build", seconds: 300, outcome: "Succeeded" },
      ];
    if (cmd === "worker_usage") return points;
    return { profile: "off", tasks: [], history: [] };
  });
  try {
    render(<Performance ids={[]} />);
    fireEvent.click(await screen.findByRole("button", { name: "10 min" }));
    expect(invoke).toHaveBeenCalledWith("performance_snapshot", {
      ids: [],
      minutes: 10,
    });
    fireEvent.click(
      await screen.findByRole("button", { name: /Recorded charts/ }),
    );
    await screen.findByText("Peak 310%");
    expect(invoke).toHaveBeenCalledWith("worker_usage", trace);
    expect(
      screen.getByRole("button", { name: "Full job", pressed: true }),
    ).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "2 min" })[1]!);
    expect(screen.queryByText("Peak 310%")).toBeNull();
    fireEvent.change(screen.getByRole("slider"), { target: { value: 220000 } });
    expect(screen.getByText("Peak 310%")).toBeTruthy();
  } finally {
    cleanup();
  }
});

it("keeps old run numbers as text and reports errors opening a known run", async () => {
  const tasks = [null, "9876543210"].map((id, slot) => ({
    slot,
    ticket: String(slot),
    repo: "a/b",
    runner: "worker",
    threads: 0,
    wait: 3,
    run: { workflow: "CI", number: String(40 + slot), id },
  }));
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === "open_job") throw Error("No browser");
    return { profile: "balanced", tasks, history: [] };
  });
  try {
    render(<ResourceManager />);
    const link = await screen.findByRole("button", {
      name: "Open CI #41 in GitHub",
    });
    expect(screen.queryByRole("button", { name: /#40/ })).toBeNull();
    expect(screen.getByText(/#40/)).toBeTruthy();
    fireEvent.click(link);
    expect(invoke).toHaveBeenCalledWith("open_job", {
      url: "https://github.com/a/b/actions/runs/9876543210",
    });
    expect((await screen.findByRole("alert")).textContent).toContain(
      "No browser",
    );
  } finally {
    cleanup();
  }
});
