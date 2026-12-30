import { useVisible } from "./visibility";
import { linkOf, useJob, useOutput } from "./job";
import { useSession } from "./session";
import { memo, useCallback, useEffect, useRef, useState } from "react";
import {
  invoke,
  message,
  type Finished,
  type Job,
  type Runner,
  type Step,
} from "./api";
import { Console } from "./runner-output";
import type { Theme } from "./theme";
import { join, time, took } from "./time";
import { Button, Icon, RESULTS, Segmented } from "./ui";

type Mark = "done" | "fail" | "now" | "next" | "skip" | "held";
const MARK_WORDS: Record<Mark, string> = {
  done: "Succeeded",
  fail: "Failed",
  now: "Running",
  next: "Waiting",
  skip: "Skipped",
  held: "Held",
};
export function MarkIcon({ mark, label }: { mark: Mark; label: string }) {
  if (mark === "now")
    return (
      <svg
        className="step-icon step-icon-live"
        width={16}
        height={16}
        viewBox="0 0 14 14"
        role="img"
        aria-label={label}
      >
        <circle cx={7} cy={7} r={2.5} fill="currentColor" />
        <circle
          className="rd-orbit"
          cx={7}
          cy={7}
          r={5.75}
          fill="none"
          stroke="currentColor"
          strokeWidth={1.5}
          strokeDasharray="24 12.13"
        />
      </svg>
    );
  const solid = mark === "done" || mark === "fail";
  const path = {
    done: "M5 8.3l2.1 2.1L11 6.2",
    fail: "M5.7 5.7l4.6 4.6M10.3 5.7l-4.6 4.6",
    skip: "M5.5 10.5l5-5",
    held: "M6.6 6.4v3.2M9.4 6.4v3.2",
    next: undefined,
  }[mark];
  return (
    <svg
      className="step-icon"
      width={16}
      height={16}
      viewBox="0 0 16 16"
      fill="none"
      stroke={solid ? "var(--ground)" : "var(--edge)"}
      strokeWidth={1.5}
      strokeLinecap="square"
      role="img"
      aria-label={label}
    >
      {solid ? (
        <circle
          cx={8}
          cy={8}
          r={7}
          stroke="none"
          fill={mark === "fail" ? "var(--fail)" : "var(--ink-soft)"}
        />
      ) : (
        <circle cx={8} cy={8} r={6} />
      )}
      {path && <path d={path} />}
    </svg>
  );
}

const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
function ago(from: string, now: number) {
  const minutes = Math.floor((now - time(from)) / 60_000);
  if (!Number.isFinite(minutes)) return "Unknown time";
  if (minutes < 1) return "just now";
  if (minutes < 60) return relative.format(-minutes, "minute");
  if (minutes < 1440) return relative.format(-Math.floor(minutes / 60), "hour");
  return relative.format(-Math.floor(minutes / 1440), "day");
}
const markOf = (step: Step): Mark =>
  step.status === "in_progress"
    ? "now"
    : step.status !== "completed"
      ? "next"
      : step.conclusion === "success" || step.conclusion === "neutral"
        ? "done"
        : step.conclusion === "failure" || step.conclusion === "timed_out"
          ? "fail"
          : "skip";
function StepOutput({
  name,
  text,
  empty,
}: {
  name: string;
  text: string;
  empty: string;
}) {
  const box = useRef<HTMLDivElement>(null);
  // Follows new output, unless someone scrolled up to read.
  const follow = useRef(true);
  useEffect(() => {
    if (box.current && follow.current)
      box.current.scrollTop = box.current.scrollHeight;
  }, [text]);
  return (
    <div
      ref={box}
      className={text ? "step-out" : "step-out step-out-empty"}
      role="log"
      tabIndex={0}
      aria-label={`${name} output`}
      onScroll={(e) => {
        const { scrollHeight, scrollTop, clientHeight } = e.currentTarget;
        follow.current = scrollHeight - scrollTop - clientHeight < 24;
      }}
    >
      {text || empty}
    </div>
  );
}

function Steps({
  runner,
  job,
  now,
  onOpen,
}: {
  runner: Runner;
  job: Job;
  now: number;
  onOpen: (url: string) => void;
}) {
  // A failure matters more than the clean-up steps that follow it.
  const main =
    job.steps.find((step) => markOf(step) === "fail") ??
    job.steps.find((step) => markOf(step) === "now");
  const [shut, setShut] = useState<number>();
  const list = useRef<HTMLOListElement>(null);
  const { text, failed } = useOutput(runner.id, job, main);
  const hasText = !!text;
  useEffect(() => {
    const box = list.current?.parentElement;
    const row = list.current?.querySelector('[data-main="true"]');
    if (!box || !row) return;
    const below =
      row.getBoundingClientRect().bottom - box.getBoundingClientRect().bottom;
    if (below > 0) box.scrollTop += below + 8;
  }, [main?.number, hasText]);
  if (!job.steps.length)
    return (
      <div className="job job-empty">
        <span className="small soft" role="status">
          {job.status === "completed"
            ? "GitHub lists no steps for this job."
            : "Waiting for the first step…"}
        </span>
      </div>
    );
  return (
    <div className="job scroll">
      <ol ref={list}>
        {job.steps.map((step) => {
          const mark = markOf(step);
          const isMain = step === main;
          const open = isMain && shut !== step.number;
          const row = (
            <>
              <MarkIcon mark={mark} label={MARK_WORDS[mark]} />
              <span>{step.name}</span>
              <span className="step-time">
                {mark === "skip"
                  ? step.conclusion === "cancelled"
                    ? "Canceled"
                    : "Skipped"
                  : mark === "now"
                    ? took(step.started_at, now)
                    : took(step.started_at, step.completed_at)}
              </span>
            </>
          );
          return (
            <li key={step.number} data-main={isMain}>
              {isMain ? (
                <button
                  type="button"
                  className="step"
                  data-now
                  aria-expanded={open}
                  onClick={() => setShut(open ? step.number : undefined)}
                >
                  {row}
                  <span className="step-go">
                    <Icon name={open ? "down" : "right"} />
                  </span>
                </button>
              ) : mark === "done" || mark === "fail" ? (
                <button
                  type="button"
                  className="step"
                  title="Open this step in GitHub"
                  onClick={() =>
                    onOpen(`${job.html_url}#step:${step.number}:1`)
                  }
                >
                  {row}
                  <span className="step-go step-go-quiet">
                    <Icon name="external" size={14} />
                  </span>
                </button>
              ) : (
                <div className="step" data-soft>
                  {row}
                  <span />
                </div>
              )}
              {open && (
                <StepOutput
                  name={step.name}
                  text={text}
                  empty={
                    failed
                      ? "Couldn’t read this step’s output. Open the job in GitHub to see it."
                      : mark === "now"
                        ? "Output shows here as the runner writes it."
                        : "Reading the output…"
                  }
                />
              )}
            </li>
          );
        })}
      </ol>
    </div>
  );
}

// Reuse the locale data across all 100 rows and subsequent history visits.
const dayLabel = new Intl.DateTimeFormat(undefined, {
  weekday: "long",
  day: "numeric",
  month: "long",
});
const clockLabel = new Intl.DateTimeFormat(undefined, {
  hour: "2-digit",
  minute: "2-digit",
});
const midnight = (at: number) => new Date(at).setHours(0, 0, 0, 0);
const dayOf = (day: number, today: number) => {
  if (!Number.isFinite(day)) return "Unknown date";
  const days = Math.round((today - day) / 86_400_000);
  return days <= 0 ? "Today" : days === 1 ? "Yesterday" : dayLabel.format(day);
};
const History = memo(function History({
  recent,
  today,
  onOpen,
}: {
  recent: Finished[];
  today: number;
  onOpen: (url: string) => void;
}) {
  const days: { day: number; jobs: { job: Finished; at: number }[] }[] = [];
  for (const job of [...recent].reverse()) {
    const at = time(job.at);
    const day = midnight(at);
    const last = days.at(-1);
    if (last && Object.is(last.day, day)) last.jobs.push({ job, at });
    else days.push({ day, jobs: [{ job, at }] });
  }
  if (!days.length)
    return (
      <div className="job job-empty">
        <span className="label">No jobs yet</span>
        <span className="small soft">Finished jobs show here.</span>
      </div>
    );
  return (
    <div className="job scroll">
      {days.map(({ day, jobs }, section) => (
        <section key={section}>
          <h3 className="small soft day">{dayOf(day, today)}</h3>
          <ul>
            {jobs.map(({ job, at }, index) => {
              const result = RESULTS[job.result] ?? "cancel";
              const mark = (
                { ok: "done", fail: "fail", cancel: "skip" } as const
              )[result];
              const word = {
                ok: "Succeeded",
                fail: "Failed",
                cancel: job.result,
              }[result];
              const { link } = job;
              const row = (
                <>
                  <MarkIcon mark={mark} label={word} />
                  <span className="code">{job.name || "Job"}</span>
                  <span className="small soft">
                    {link && join(link.workflow, link.branch)}
                  </span>
                  <span className="step-time">{took(job.started, job.at)}</span>
                  <span className="step-time">
                    {Number.isFinite(at) ? clockLabel.format(at) : "—"}
                  </span>
                </>
              );
              return (
                <li key={job.at + job.name + ":" + index}>
                  {link ? (
                    <button
                      type="button"
                      className="step past"
                      title={`${word}. Open in GitHub`}
                      onClick={() => onOpen(link.url)}
                    >
                      {row}
                      <span className="step-go step-go-quiet">
                        <Icon name="external" size={14} />
                      </span>
                    </button>
                  ) : (
                    <div className="step past" title={word}>
                      {row}
                      <span />
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        </section>
      ))}
      <p className="small soft job-note">
        RunnerDeck keeps the last 100 jobs. Older ones are on GitHub.
      </p>
    </div>
  );
});

type Tab = "job" | "history" | "output";
/** Finds jobs on GitHub that finished while RunnerDeck wasn't there to see them. */
export function useHistoryLinks(runners: Runner[], signedIn: boolean) {
  const visible = useVisible();
  const { history: lookedUp } = useSession();
  const wanted = runners.flatMap((runner) => {
    const last = runner.recent[runner.recent.length - 1] as
      Finished | undefined;
    const before = lookedUp.get(runner.identity);
    // Once for what is already there, then only for a new job that was missed.
    return !last ||
      runner.recent.every((job) => job.link) ||
      before === last.at ||
      (before && last.link)
      ? []
      : [{ id: runner.id, identity: runner.identity, at: last.at }];
  });
  const jobs = JSON.stringify(wanted);
  useEffect(() => {
    if (!visible || !signedIn || jobs === "[]") return;
    const timer = setTimeout(() => {
      for (const { id, identity, at } of JSON.parse(jobs) as typeof wanted) {
        lookedUp.set(identity, at);
        invoke("link_history", { id }).catch(() => lookedUp.delete(identity));
      }
    }, 1500);
    return () => clearTimeout(timer);
  }, [signedIn, jobs, lookedUp, visible]);
}

export function Activity({
  runner,
  theme,
  signedIn,
  onSignIn,
  onError,
}: {
  runner: Runner;
  theme: Theme;
  signedIn: boolean;
  onSignIn: () => void;
  onError: (error: string) => void;
}) {
  const running = !!runner.current_job;
  const last = runner.recent[runner.recent.length - 1] as Finished | undefined;
  // Follows the runner until someone picks a tab.
  const [picked, setPicked] = useState<Tab>();
  const tab = picked ?? (running || !last || last.link ? "job" : "history");
  const { job, error, retry } = useJob(runner, signedIn && tab === "job");
  const [now, setNow] = useState(Date.now);
  const visible = useVisible();
  // Avoid rebuilding 100 rows when someone briefly checks the runner log.
  // Only the current runner's unchanged history is eligible for reuse.
  const [previousHistory, setPreviousHistory] = useState<Finished[]>();
  const reuseHistory =
    visible && tab === "output" && previousHistory === runner.recent;
  useEffect(() => {
    if (!previousHistory) return;
    if (!reuseHistory) {
      setPreviousHistory(undefined);
      return;
    }
    const release = setTimeout(() => setPreviousHistory(undefined), 5000);
    return () => clearTimeout(release);
  }, [previousHistory, reuseHistory]);
  const ticking =
    tab === "job" && (running || (!!job && job.status !== "completed"));
  useEffect(() => {
    if (!visible || tab === "output") return;
    const timer = setInterval(
      () => setNow(Date.now()),
      ticking ? 1000 : 30_000,
    );
    setNow(Date.now());
    return () => clearInterval(timer);
  }, [tab, ticking, visible]);

  useHistoryLinks([runner], signedIn);

  const openUrl = useCallback(
    (url: string) =>
      void invoke("open_job", { url }).catch((e) => onError(message(e))),
    [onError],
  );
  const name = job?.name ?? runner.current_job ?? last?.name;
  const link = job ? linkOf(job) : running ? runner.current_link : last?.link;
  const failed = job
    ? job.status === "completed" && job.conclusion === "failure"
    : !running && !!last && RESULTS[last.result] === "fail";
  const canceled = job?.conclusion === "cancelled";
  const started =
    job?.started_at ?? (running ? runner.current_started : null) ?? "";
  const ended =
    job?.status === "completed"
      ? job.completed_at
      : running || job
        ? null
        : last?.at;
  const heading = {
    job: name || "Job",
    history: "Job history",
    output: "Runner output",
  }[tab];
  const note = {
    job: !name
      ? "Nothing running"
      : join(
          canceled && "Canceled",
          link?.workflow,
          link?.branch,
          ended
            ? `${ago(ended, now)}${
                took(started || last?.started || null, ended) &&
                `, took ${took(started || last?.started || null, ended)}`
              }`
            : started && `started ${took(started, now)} ago`,
        ),
    history: last
      ? runner.recent.length === 1
        ? "1 job"
        : `Last ${runner.recent.length} jobs, newest first`
      : "No jobs yet",
    output: "What the runner itself prints",
  }[tab];
  return (
    <section className="activity" aria-label="Activity">
      <header className="activity-head">
        <div className="stack">
          <h2 className="heading wrap">{heading}</h2>
          <span className="small soft wrap">
            {tab === "job" && failed && (
              <>
                <b className="failed">Failed</b>
                {note && " · "}
              </>
            )}
            {note}
          </span>
        </div>
        <div className="row gap-2">
          {tab === "job" && link && (
            <Button icon="external" onClick={() => openUrl(link.url)}>
              Open in GitHub
            </Button>
          )}
          <Segmented<Tab>
            label="Activity"
            options={[
              { value: "job", label: !running && last ? "Last job" : "Job" },
              { value: "history", label: "History" },
              { value: "output", label: "Runner output" },
            ]}
            value={tab}
            onChange={(next) => {
              setPreviousHistory(
                tab === "history" && next === "output"
                  ? runner.recent
                  : undefined,
              );
              setPicked(next);
            }}
          />
        </div>
      </header>
      {(tab === "history" || reuseHistory) && (
        <div className="activity-history" hidden={tab !== "history"}>
          <History
            recent={runner.recent}
            today={midnight(now)}
            onOpen={openUrl}
          />
        </div>
      )}
      {tab === "history" ? null : tab === "output" ? (
        <Console runner={runner} theme={theme} />
      ) : job && signedIn ? (
        <Steps
          key={job.html_url}
          runner={runner}
          job={job}
          now={now}
          onOpen={openUrl}
        />
      ) : (
        <div className="job job-empty">
          {!name ? (
            <>
              <span className="label">No job yet</span>
              <span className="small soft">
                When this runner picks up a job, its steps show here.
              </span>
            </>
          ) : !signedIn ? (
            <>
              <span className="label">Connect GitHub to see the steps</span>
              <span className="small soft">
                RunnerDeck gets them from GitHub.
              </span>
              <Button small onClick={onSignIn}>
                Connect GitHub
              </Button>
            </>
          ) : error ? (
            <>
              <span className="label">Couldn’t get this job’s steps</span>
              <span className="small soft wrap" role="alert">
                {error}
              </span>
              <Button small onClick={retry}>
                Try again
              </Button>
            </>
          ) : running || link ? (
            <span className="small soft" role="status">
              Looking for this job on GitHub…
            </span>
          ) : (
            <span className="small soft">
              RunnerDeck couldn’t find this job on GitHub, so its steps aren’t
              available.
            </span>
          )}
        </div>
      )}
    </section>
  );
}
