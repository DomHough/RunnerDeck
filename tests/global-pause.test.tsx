// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { invoke } from "../src/api";
import { useGlobalPause } from "../src/global-pause";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
function Controls() {
  const pause = useGlobalPause();
  return (
    <>
      {pause.banner}
      {pause.control}
    </>
  );
}
beforeEach(() => {
  vi.useFakeTimers();
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
  };
  call.mockReset().mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
const click = (name: string) =>
  fireEvent.click(
    within(screen.queryByRole("dialog") ?? document.body).getByRole("button", {
      name,
    }),
  );
const tick = async (ms = 0) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
const paused = {
  until: Math.floor(Date.now() / 1000) + 1800,
  targets: [],
  immediate: false,
  resuming: false,
};
it("validates custom minutes, shows a countdown and supports extension and early resume", async () => {
  render(<Controls />);
  await tick();
  click("Pause all runners");
  fireEvent.change(screen.getByLabelText("Pause for"), {
    target: { value: "custom" },
  });
  expect(
    screen
      .getByRole("button", { name: "Pause runners" })
      .hasAttribute("disabled"),
  ).toBe(true);
  fireEvent.change(screen.getByLabelText("Minutes"), {
    target: { value: "30" },
  });
  call.mockResolvedValue({
    ...paused,
    until: Math.floor(Date.now() / 1000) + 1800,
  });
  click("Pause runners");
  await tick();
  expect(call).toHaveBeenLastCalledWith("global_pause", {
    request: "pause",
    minutes: 30,
    immediate: false,
  });
  expect(screen.getByText("All runners paused")).toBeTruthy();
  await tick(1000);
  expect(screen.getByText("Resuming in 29m 59s")).toBeTruthy();
  click("Extend pause");
  fireEvent.change(screen.getByLabelText("Extend by"), {
    target: { value: "manual" },
  });
  call.mockResolvedValue({ ...paused, until: null });
  click("Extend pause");
  await tick();
  expect(call).toHaveBeenLastCalledWith("global_pause", {
    request: "extend",
    minutes: undefined,
    immediate: false,
  });
  expect(screen.getByText("Until you resume")).toBeTruthy();
  call.mockResolvedValue(null);
  click("Resume now");
  await tick();
  expect(call).toHaveBeenLastCalledWith(
    "global_pause",
    expect.objectContaining({ request: "resume" }),
  );
  expect(screen.queryByText("All runners paused")).toBeNull();
});
it("shows pending work and requires confirmation before an immediate stop", async () => {
  call.mockResolvedValue({
    ...paused,
    targets: [
      {
        id: "a/b/build",
        stopped: false,
        inhibited: true,
        error: "Waiting for the current job to finish",
      },
    ],
  });
  render(<Controls />);
  await tick();
  expect(screen.getByText(/1 pending/)).toBeTruthy();
  click("Stop immediately");
  expect(screen.getByRole("alert").textContent).toContain("cancel active jobs");
  click("Cancel");
  expect(call).toHaveBeenCalledTimes(1);
  click("Stop immediately");
  click("Stop immediately");
  await tick();
  expect(call).toHaveBeenLastCalledWith(
    "global_pause",
    expect.objectContaining({ request: "force", immediate: true }),
  );
});
it("opens from the tray and preserves the choice on failure", async () => {
  render(<Controls />);
  await tick();
  act(() => {
    window.dispatchEvent(new Event("runnerdeck-pause"));
  });
  fireEvent.change(screen.getByLabelText("Pause for"), {
    target: { value: "manual" },
  });
  fireEvent.click(screen.getByLabelText("Stop immediately"));
  call.mockRejectedValueOnce("Installation is busy");
  click("Stop immediately");
  await tick();
  expect(screen.getByText("Installation is busy")).toBeTruthy();
  expect(call).toHaveBeenLastCalledWith("global_pause", {
    request: "pause",
    minutes: undefined,
    immediate: true,
  });
});
