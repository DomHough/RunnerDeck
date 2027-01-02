import { QueueSection } from "./QueueSection";
import { LocalQueue } from "./ResourceManager";
import { useVisible } from "./visibility";
import type { AccountSession } from "./session";
import { createContext, useContext, useEffect, useState } from "react";
import {
  invoke,
  labelsOf,
  message,
  sameLabel,
  splitLabels,
  type Batch,
  type Held,
  type JobQueue,
  type Runner,
  type Waiting,
} from "./api";
import { MarkIcon } from "./activity";
import { check, has, machineWords } from "./labels";
import { join, took } from "./time";
import { Banner, Button, Icon } from "./ui";

export type QueueState = {
  /** Undefined until GitHub has answered once. */
  queue?: JobQueue;
  error: string;
  refresh: () => void;
};
/** Keeps an eye on waiting jobs: closely while the page is open, now and then for the sidebar's count. */
export function useQueue(
  runners: Runner[],
  session: AccountSession,
  open: boolean,
): QueueState {
  const repos = [
    ...new Map(
      runners
        .filter((r) => r.registered)
        .map((r) => [r.repo.toLowerCase(), r.repo]),
    ).values(),
  ]
    .sort()
    .join("\n");
  const [state, setState] = useState({ repos: "", error: "" } as {
    session?: AccountSession;
    repos: string;
    queue?: JobQueue;
    error: string;
  });
  const [attempt, setAttempt] = useState(0);
  const visible = useVisible();
  useEffect(() => {
    if (!visible) return;
    if (!session.login || !repos) {
      setState({ repos: "", error: "" });
      return;
    }
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const look = async () => {
      let requests = 0;
      try {
        const queue = await invoke<JobQueue>("job_queue", {
          repos: repos.split("\n"),
        });
        requests = queue.requests;
        if (live) setState({ session, repos, queue, error: "" });
      } catch (e) {
        if (live) setState({ session, repos, error: message(e) });
      }
      // GitHub allows 5,000 requests an hour, and following a job needs some of them.
      const wait = open
        ? Math.max(15_000, requests * 1500)
        : Math.max(60_000, requests * 6000);
      if (live) timer = setTimeout(look, wait);
    };
    void look();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [repos, session, open, attempt, visible]);
  const current = state.session === session && state.repos === repos;
  return {
    queue: !repos
      ? { jobs: [], held: [], failed: [], requests: 0 }
      : current
        ? state.queue
        : undefined,
    error: current ? state.error : "",
    refresh: () => setAttempt((old) => old + 1),
  };
}

export type Pending = { name: string; repo: string; batch: Batch };
type Fix = { label: string; run: () => void };
type Entry = {
  job: Waiting;
  say: string;
  stuck: boolean;
  fix?: Fix & { id: string };
  /** The one busy runner this waits for, when no other could take it. */
  only?: Runner;
};
const either = (names: string[]) =>
  names.length > 3
    ? `one of ${names.length} runners`
    : names.length > 1
      ? `${names.slice(0, -1).join(", ")} or ${names[names.length - 1]}`
      : names[0];

/** What it takes to work out who can take a job. */
export type QueueContext = {
  runners: Runner[];
  pending: Pending[];
  machine: string[];
  busy: ReadonlyMap<string, string>;
  onStart: (runner: Runner) => void;
  onAddLabels: (runner: Runner, labels: string[]) => void;
};
/** Waiting jobs, oldest first, and what each one waits for. */
export function sortQueue(jobs: Waiting[] | undefined, context: QueueContext) {
  const entries = oldestFirst(jobs ?? []).map((job) => sort(job, context));
  return {
    stuck: entries.filter((entry) => entry.stuck),
    waiting: entries.filter((entry) => !entry.stuck),
  };
}
function sort(
  job: Waiting,
  { runners, pending, machine, onStart, onAddLabels }: QueueContext,
): Entry {
  const need = (labels: string[]) =>
    check({ labels: job.labels, known: true }, machine, labels);
  const here = runners.filter(
    (r) => r.registered && sameLabel(r.repo, job.repo),
  );
  const able = here.filter((r) => need(labelsOf(r)).ok);
  const up = able.filter((r) => r.running);
  const soon = pending.filter(
    (p) =>
      !p.batch.error &&
      sameLabel(p.repo, job.repo) &&
      need(splitLabels(p.batch.labels)).ok,
  );
  const free = up.find((r) => !r.current_job);
  if (free)
    return {
      job,
      stuck: false,
      say: `${free.name} is free and should take it`,
    };
  if (up.length)
    return {
      job,
      stuck: false,
      say: `Waiting for ${either(up.map((r) => r.name))}`,
      only: able.length === 1 && !soon.length ? up[0] : undefined,
    };
  if (soon[0])
    return {
      job,
      stuck: false,
      say: `Waiting for ${soon[0].name} to be set up`,
    };
  const first = able[0];
  if (first)
    return {
      job,
      stuck: true,
      say:
        able.length === 1
          ? `${first.name} is stopped`
          : `${able.length} runners could take it, but they’re stopped`,
      fix: {
        id: first.id,
        label: `Start ${first.name}`,
        run: () => onStart(first),
      },
    };
  // The runner that is closest to having every label, and running if two are as close.
  const near = here
    .map((runner) => ({ runner, ...need(labelsOf(runner)) }))
    .sort(
      (a, b) =>
        a.missing.length - b.missing.length ||
        Number(b.runner.running) - Number(a.runner.running),
    )[0];
  if (!near) return { job, stuck: true, say: "No runner here can take it" };
  if (near.wrong.length)
    return { job, stuck: true, say: machineWords(near.wrong) };
  const { missing, runner } = near;
  const known = missing.some((label) =>
    here.some((r) => has(labelsOf(r), label)),
  );
  const labels = `${missing.length === 1 ? "label" : "labels"} ${missing.join(", ")}`;
  return {
    job,
    stuck: true,
    say: known
      ? `No runner has every label. ${runner.name} lacks the ${labels}`
      : `No runner has the ${labels}`,
    fix: {
      id: runner.id,
      label: `Add to ${runner.name}`,
      run: () => onAddLabels(runner, missing),
    },
  };
}

function Row({
  icon,
  name,
  from,
  say,
  fix,
  fixDisabled,
  since,
  url,
  onOpen,
}: {
  icon: React.ReactNode;
  name: string;
  from: string;
  say: string;
  fix?: Fix;
  fixDisabled?: boolean;
  since: string | null;
  url?: string;
  onOpen: (url: string) => void;
}) {
  return (
    <li>
      {icon}
      <div className="queue-job">
        <span className="code wrap">{name}</span>
        <span className="small soft wrap">{from}</span>
      </div>
      <div className="queue-say">
        <span className="wrap">{say}</span>
        {fix && (
          <Button small disabled={fixDisabled} onClick={fix.run}>
            {fix.label}
          </Button>
        )}
      </div>
      <Elapsed since={since} />
      {url ? (
        <Button
          variant="quiet"
          small
          icon="external"
          iconOnly={`Open ${name} in GitHub`}
          onClick={() => onOpen(url)}
        />
      ) : (
        <span />
      )}
    </li>
  );
}

export function QueueRow({
  entry: { job, say, fix, stuck },
  busy,
  onOpen,
}: {
  entry: Entry;
  busy: ReadonlyMap<string, string>;
  onOpen: (url: string) => void;
}) {
  return (
    <Row
      icon={
        stuck ? (
          <span className="warn-mark">
            <Icon name="warning" />
          </span>
        ) : (
          <MarkIcon mark="next" label="Waiting" />
        )
      }
      name={job.name}
      from={join(job.link.workflow, job.link.branch, job.repo)}
      say={say}
      fix={fix}
      fixDisabled={fix && busy.has(fix.id)}
      since={job.since}
      url={job.link.url}
      onOpen={onOpen}
    />
  );
}
export const oldestFirst = <T extends { since: string | null }>(items: T[]) =>
  [...items].sort((a, b) => (a.since ?? "").localeCompare(b.since ?? ""));
/** Says what has to end before a held run can go, and which runner that is on. */
export function heldBehind({ place }: Held, runners: Runner[]) {
  const { ahead, holder } = place;
  if (!holder) return "Waiting for another run to finish";
  const on = runners.find(
    (r) =>
      r.running &&
      r.current_job &&
      r.current_link?.url.includes(`/actions/runs/${holder.run}/`),
  );
  const first = `${holder.name} is running${on ? ` on ${on.name}` : ""}`;
  return ahead && ahead > 1 ? `${ahead} runs ahead. ${first}` : first;
}
export function HeldRow({
  item,
  runners,
  onOpen,
}: {
  item: Held;
  runners: Runner[];
  onOpen: (url: string) => void;
}) {
  return (
    <Row
      icon={<MarkIcon mark="held" label="Held" />}
      name={item.name}
      from={join(item.link.workflow, item.link.branch, item.repo)}
      say={heldBehind(item, runners)}
      since={item.since}
      url={item.link.url}
      onOpen={onOpen}
    />
  );
}
// Only elapsed labels subscribe to ticks. Large queue and repository pages
// need no extra label matching or history sorting when a second passes.
const Now = createContext(0);
function Elapsed({ since }: { since: string | null }) {
  return <span className="step-time">{took(since, useContext(Now))}</span>;
}
export function QueueClock({
  active = true,
  children,
}: {
  active?: boolean;
  children: React.ReactNode;
}) {
  const [now, setNow] = useState(Date.now);
  const visible = useVisible();
  useEffect(() => {
    if (!active || !visible) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [active, visible]);
  return <Now.Provider value={now}>{children}</Now.Provider>;
}

export function QueuePage({
  state,
  context,
  signedIn,
  onDuplicate,
  onShow,
  onSignIn,
  onError,
}: {
  state: QueueState;
  context: QueueContext;
  signedIn: boolean;
  onDuplicate: (runner: Runner) => void;
  onShow: (runner: Runner) => void;
  onSignIn: () => void;
  onError: (error: string) => void;
}) {
  const openUrl = (url: string) =>
    void invoke("open_job", { url }).catch((e) => onError(message(e)));
  const { queue, error, refresh } = state;
  const { stuck, waiting } = sortQueue(queue?.jobs, context);
  const { runners, busy } = context;
  const held = queue?.held ?? [];
  const working = runners.filter((r) => r.running && r.current_job);
  // Several jobs behind one runner could run side by side on a second one.
  const alone = waiting.flatMap((entry) => entry.only ?? []);
  const bottleneck = alone.find((r) => alone.filter((o) => o === r).length > 1);
  const row = (entry: Entry) => (
    <QueueRow
      key={entry.job.link.url}
      entry={entry}
      busy={busy}
      onOpen={openUrl}
    />
  );
  return (
    <main className="page scroll">
      <div className="queue">
        <div className="stack gap-1">
          <h1 className="page-title">Queue</h1>
          <p className="small soft">
            Jobs waiting for local capacity or a runner across all repositories.
          </p>
        </div>
        <LocalQueue />
        {!signedIn ? (
          <Banner
            title="Connect GitHub to see waiting jobs"
            action="Connect GitHub"
            onAction={onSignIn}
          />
        ) : error ? (
          <Banner
            tone="fail"
            title="Couldn’t check for waiting jobs"
            action="Try again"
            onAction={refresh}
          >
            {error}
          </Banner>
        ) : (
          queue?.failed.map(([repo, reason]) => (
            <Banner key={repo} title={`Couldn’t check ${repo}`}>
              {reason}
            </Banner>
          ))
        )}
        <QueueClock
          active={
            stuck.length + waiting.length + held.length + working.length > 0
          }
        >
          {stuck.length > 0 && (
            <QueueSection
              items={stuck}
              title="Can’t run yet"
              note="No runner of yours can take these as things are."
            >
              {row}
            </QueueSection>
          )}
          {waiting.length > 0 && (
            <QueueSection
              items={waiting}
              footer={
                bottleneck && (
                  <div className="queue-tip">
                    <span className="small wrap">
                      Only {bottleneck.name} can take{" "}
                      {alone.filter((r) => r === bottleneck).length} of these
                      jobs, one at a time. A second runner like it could start
                      one now.
                    </span>
                    <Button
                      small
                      icon="copy"
                      onClick={() => onDuplicate(bottleneck)}
                    >
                      Duplicate {bottleneck.name}
                    </Button>
                  </div>
                )
              }
              title="Waiting"
              note="Oldest first. GitHub decides the final order."
            >
              {row}
            </QueueSection>
          )}
          {held.length > 0 && (
            <QueueSection
              items={oldestFirst(held)}
              title="Held by their workflow"
              note="It only lets one run go at a time, whichever runners are free."
            >
              {(item) => (
                <HeldRow
                  key={item.link.url}
                  item={item}
                  runners={runners}
                  onOpen={openUrl}
                />
              )}
            </QueueSection>
          )}
          {signedIn &&
            !error &&
            !stuck.length &&
            !waiting.length &&
            !held.length && (
              <p className="body soft" role="status">
                {!queue
                  ? "Checking GitHub for waiting jobs…"
                  : "No jobs are waiting on GitHub."}
              </p>
            )}
          {working.length > 0 && (
            <QueueSection items={working} title="Running">
              {(runner) => (
                <Row
                  key={runner.id}
                  icon={<MarkIcon mark="now" label="Running" />}
                  name={runner.current_job ?? ""}
                  from={join(
                    runner.current_link?.workflow,
                    runner.current_link?.branch,
                    runner.repo,
                  )}
                  say={runner.name}
                  fix={{ label: "Show", run: () => onShow(runner) }}
                  since={runner.current_started}
                  url={runner.current_link?.url}
                  onOpen={openUrl}
                />
              )}
            </QueueSection>
          )}
        </QueueClock>
      </div>
    </main>
  );
}
