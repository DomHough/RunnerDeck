import { invoke } from "@tauri-apps/api/core";

/** Where a job is on GitHub. */
export type JobLink = {
  url: string;
  workflow: string;
  branch: string;
  /** When GitHub queued it. */
  queued: string | null;
};
export type Finished = {
  at: string;
  name: string;
  result: string;
  started: string | null;
  link: JobLink | null;
};
export type Step = {
  number: number;
  name: string;
  status: string;
  conclusion: string | null;
  started_at: string | null;
  completed_at: string | null;
};
export type Job = {
  name: string;
  created_at: string | null;
  status: string;
  conclusion: string | null;
  started_at: string | null;
  completed_at: string | null;
  html_url: string;
  workflow_name: string | null;
  head_branch: string | null;
  steps: Step[];
};
export type Runner = {
  identity: string;
  id: string;
  repo: string;
  name: string;
  labels: string;
  path: string;
  service: boolean;
  running: boolean;
  disconnected?: boolean;
  jobs: number;
  current_job: string | null;
  current_started: string | null;
  current_link: JobLink | null;
  recent: Finished[];
  registered: boolean;
  ephemeral?: boolean;
  supervised?: boolean;
  renewing?: boolean;
  cycle_error?: string | null;
};
export type Snapshot = {
  revision?: string;
  issues: string[];
  root: string;
  runners: Runner[];
};
export type Registration = {
  ephemeral?: boolean;
  repo: string;
  name: string;
  labels: string;
  service: boolean;
};
/** Runners registered from one form. They are set up in the background, one after another. */
export type Batch = Omit<Registration, "name"> & {
  id: number;
  names: string[];
  /** How many are finished. The next one is under way, or stopped with `error`. */
  done: number;
  error?: string;
};
export type Release = {
  version: string;
  url: string;
  prerelease: boolean;
  newer: boolean;
  installable: boolean;
};
export type DevicePrompt = {
  user_code: string;
  verification_uri: string;
  expires_in: number;
  interval: number;
};
export type DevicePoll =
  | { status: "pending"; interval: number }
  | { status: "connected"; login: string; persistent: boolean }
  | { status: "expired" };
/** A job GitHub is holding until a self-hosted runner takes it. */
export type Waiting = {
  repo: string;
  name: string;
  link: JobLink;
  since: string | null;
  labels: string[];
};
/** A run, or one of its jobs, that its workflow's `concurrency` setting holds back. */
export type Held = {
  repo: string;
  name: string;
  link: JobLink;
  since: string | null;
  /** Empty when GitHub doesn't say what goes first. */
  place: {
    ahead: number | null;
    holder: { run: number; name: string } | null;
  };
};
export type JobQueue = {
  jobs: Waiting[];
  held: Held[];
  failed: [repo: string, error: string][];
  requests: number;
};
export type LogCursor = { file: string; offset: number };
export type LogChunk = { source: string; cursor: LogCursor; data: string };
/** One set of labels a workflow file asks for. `known` is false when it is only decided at run time. */
export type Requirement = {
  file: string;
  /** The workflow's name as GitHub shows it on its jobs. */
  name: string;
  jobs: string[];
  labels: string[];
  known: boolean;
};
export type Platform = "macos" | "windows" | "linux";
export type RunnerState =
  "idle" | "working" | "disconnected" | "stopped" | "unregistered";

export const message = (error: unknown) =>
  typeof error === "string"
    ? error
    : typeof error === "object" &&
        error !== null &&
        "message" in error &&
        typeof error.message === "string"
      ? error.message
      : String(error);

export const stateOf = (runner: Runner): RunnerState =>
  !runner.registered
    ? "unregistered"
    : runner.disconnected
      ? "disconnected"
      : !runner.running
        ? "stopped"
        : runner.current_job
          ? "working"
          : "idle";

export const labelsOf = (runner: Runner) => splitLabels(runner.labels);
export const splitLabels = (text: string) =>
  text
    .split(",")
    .map((label) => label.trim())
    .filter(Boolean);
export const sameLabel = (a: string, b: string) =>
  a.toLowerCase() === b.toLowerCase();

/** Words that depend on the computer RunnerDeck is running on. */
export const PLATFORM: Record<
  Platform,
  { computer: string; store: string; service: string }
> = {
  macos: {
    computer: "this Mac",
    store: "macOS Keychain",
    service: "macOS service. Starts when you log in.",
  },
  windows: {
    computer: "this PC",
    store: "Windows Credential Manager",
    service:
      "Windows service. Starts with Windows. Needs RunnerDeck to run as Administrator.",
  },
  linux: {
    computer: "this computer",
    store: "your system keyring",
    service: "systemd service. Starts when you log in.",
  },
};
export const startHint = (platform: Platform, service: boolean) =>
  service
    ? PLATFORM[platform].service
    : "You start it. It keeps going if you quit RunnerDeck.";

export async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Some webviews refuse the clipboard API for the app's own address.
    const area = document.createElement("textarea");
    area.value = text;
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.append(area);
    area.select();
    document.execCommand("copy");
    area.remove();
  }
}

export { invoke };

export type RunnerAction =
  | "start"
  | "stop"
  | "service"
  | "foreground"
  | "destroy"
  | "once"
  | "ephemeral";
export type Interruption = {
  job: string | null;
  started: string | null;
  busy: boolean | null;
};
export function runAction(
  { id, identity }: Runner,
  action: RunnerAction,
  accepted?: Interruption,
) {
  return invoke<Interruption | null>("runner_action", {
    id,
    identity,
    action,
    accepted,
  });
}
