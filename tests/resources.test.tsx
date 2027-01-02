// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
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
    const control = await screen.findByLabelText("Build profile");
    fireEvent.change(control, { target: { value: "balanced" } });
    await screen.findByText(/Up to two jobs/);
    expect(screen.getByText(/Restart when idle to activate/)).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("resource_manager", {
      profile: "balanced",
    });
    expect(screen.getByText(/Waiting for capacity · 7s/)).toBeTruthy();
    view.unmount();
    render(<ResourceManager />);
    await screen.findByText(/Up to two jobs/);
  } finally {
    cleanup();
  }
});

it("shows managed history alongside the independent manual guide", async () => {
  vi.mocked(invoke).mockImplementation(async (cmd) => {
    switch (cmd) {
      case "performance_snapshot":
        return {
          cores: 8,
          total: 16 * 2 ** 30,
          memory: 0,
          swap: 0,
          cpu: 0,
          workers: [],
        };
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
