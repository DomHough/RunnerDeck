import { QueueSection } from "./QueueSection";
import { sameLabel } from "./api";
import { Button } from "./ui";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useVisible } from "./visibility";

type Task = {
  ticket: string;
  repo?: string | null;
  run?: {
    id?: string | null;
    workflow: string | null;
    branch: string | null;
    number: string | null;
  } | null;
  slot: number;
  started: number;
  runner: string;
  threads: number;
  wait: number;
  seconds: number;
  peak: number;
  cpu: number;
  code: number | null;
};
const profiles = {
  off: "Jobs run with their original settings.",
  personal: "One job at a time · 50% of logical cores · 6 GiB memory reserve",
  balanced: "Up to two jobs · 75% of logical cores · 4 GiB memory reserve",
  dedicated: "Up to three jobs · 90% of logical cores · 2 GiB memory reserve",
};
type Profile = keyof typeof profiles;
type Report = {
  profile: Profile;
  tasks: Task[];
  history: Task[];
  hooks?: { configured: number; restart: string[]; warnings: string[] } | null;
};

function useResourceManager() {
  const [report, setReport] = useState<Report>();
  const [summary, setSummary] = useState<Report["hooks"]>();
  const [pollError, setPollError] = useState("");
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const visible = useVisible();
  useEffect(() => {
    if (!visible || saving) return;
    let closed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        const result = await invoke<Report>("resource_manager", {
          profile: null,
        });
        if (!closed) {
          setReport(result);
          setPollError("");
        }
      } catch (e) {
        if (!closed) setPollError(String(e));
      } finally {
        if (!closed) timer = setTimeout(poll, 3000);
      }
    }
    void poll();
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }, [visible, saving]);
  async function save(change: { profile: Profile } | { next: string }) {
    if ("profile" in change) setSummary(undefined);
    setSaving(true);
    try {
      const saved = await invoke<Report>("resource_manager", change);
      setReport(saved);
      if ("profile" in change) setSummary(saved.hooks);
      setPollError("");
      setError("");
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }
  async function openRun(repo: string, id: string) {
    try {
      await invoke("open_job", {
        url: `https://github.com/${repo}/actions/runs/${id}`,
      });
      setError("");
    } catch (e) {
      setError(`Couldn’t open the workflow run. ${String(e)}`);
    }
  }
  return { report, summary, pollError, error, saving, save, openRun };
}

type Manager = ReturnType<typeof useResourceManager>;

export function LocalQueue({ repo }: { repo?: string }) {
  const manager = useResourceManager();
  return (
    <>
      {manager.pollError && (
        <p role="alert">Couldn’t check the local queue. {manager.pollError}</p>
      )}
      {manager.error && <p role="alert">{manager.error}</p>}
      <LocalQueueSection manager={manager} repo={repo} />
    </>
  );
}

function LocalQueueSection({
  manager,
  repo,
  hideEmpty,
}: {
  manager: Manager;
  repo?: string;
  hideEmpty?: boolean;
}) {
  const { report, saving, save } = manager;
  if (!report) return null;
  const waiting =
    report.profile === "off" ? [] : report.tasks.filter((t) => !t.threads);
  // Preserve positions in the shared queue even when showing a single repository.
  const items = waiting
    .map((task, index) => ({ task, position: index + 1 }))
    .filter(({ task }) => !repo || (task.repo && sameLabel(task.repo, repo)));
  if (hideEmpty && !items.length) return null;
  const note =
    report.profile === "off"
      ? "Local scheduling is off. Choose a profile in Performance to enable it."
      : !items.length
        ? repo
          ? "No jobs from this repository are waiting for local capacity."
          : "No jobs are waiting for local capacity."
        : repo
          ? "Positions are shared across repositories. Do next moves a job to the front of the local queue."
          : "Choose which job gets the next available capacity. GitHub’s queue stays unchanged.";
  return (
    <QueueSection title="Local queue" note={note} items={items}>
      {({ task, position }) => (
        <li className="local-queue-row" key={task.ticket || task.slot}>
          <div className="queue-job wrap" id={`local-run-${task.slot}`}>
            {(task.run?.workflow || task.run?.number) && (
              <b>
                <bdi>{task.run.workflow || "Run"}</bdi>
                {task.run.number &&
                  (task.repo &&
                  task.run.id &&
                  /^[1-9]\d*$/.test(task.run.id) ? (
                    <>
                      {" "}
                      <button
                        type="button"
                        className="table-link"
                        aria-label={`Open ${task.run.workflow || "run"} #${task.run.number} in GitHub`}
                        title="Open workflow run in GitHub"
                        onClick={() => {
                          if (task.repo && task.run?.id)
                            void manager.openRun(task.repo, task.run.id);
                        }}
                      >
                        #{task.run.number}
                      </button>
                    </>
                  ) : (
                    ` #${task.run.number}`
                  ))}
              </b>
            )}
            <span>
              {position}. {task.runner}
            </span>
            {!repo && task.repo && (
              <span className="small soft">{task.repo}</span>
            )}
          </div>
          <div className="queue-job wrap" id={`local-ref-${task.slot}`}>
            {task.run?.branch && (
              <bdi className="code-small">{task.run.branch}</bdi>
            )}
            <span className="small soft">
              Waiting for capacity · {task.wait}s
            </span>
          </div>
          {position === 1 ? (
            <b>Next</b>
          ) : (
            <Button
              small
              disabled={saving || !task.ticket}
              aria-label={`Do next on ${task.runner}`}
              aria-describedby={`local-run-${task.slot} local-ref-${task.slot}`}
              onClick={() => void save({ next: task.ticket })}
            >
              Do next
            </Button>
          )}
        </li>
      )}
    </QueueSection>
  );
}

export function ResourceManager() {
  const manager = useResourceManager();
  const { report, summary, pollError, error, saving, save } = manager;
  return (
    <section className="perf-plan">
      <div className="perf-line">
        <h3>Resource manager</h3>
        {report && (
          <label>
            Build profile{" "}
            <select
              disabled={saving}
              value={report.profile}
              onChange={(e) =>
                void save({ profile: e.target.value as Profile })
              }
            >
              {Object.keys(profiles).map((p) => (
                <option value={p} key={p}>
                  {p.charAt(0).toUpperCase() + p.slice(1)}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      {pollError && <p role="alert">{pollError}</p>}
      {error && <p role="alert">{error}</p>}
      {report && (
        <>
          <p>{profiles[report.profile]}</p>
          <p>
            Choosing a profile installs a local job-start hook on registered
            runners. Workflows stay unchanged. Restart runners already online
            once when idle to load the hook.
          </p>
          {report.profile !== "off" && (
            <p>
              <button
                type="button"
                disabled={saving}
                onClick={() => void save({ profile: report.profile })}
              >
                Recheck runners
              </button>
            </p>
          )}
          {summary && (
            <div role="status">
              {report.profile !== "off" && (
                <p>{summary.configured} runners configured.</p>
              )}
              {summary.restart.length > 0 && (
                <p>
                  Restart when idle to activate · {summary.restart.join(", ")}
                </p>
              )}
              {summary.warnings.map((w, i) => (
                <strong key={i}>{w}</strong>
              ))}
            </div>
          )}
          <details>
            <summary>How job scheduling works</summary>
            <p>
              Jobs share capacity across runners using this account, even with
              the app closed. Waiting starts after GitHub assigns a job and
              counts toward its timeout. After 30 minutes the job proceeds
              without limits.
            </p>
            <p>
              Active jobs keep their slots. New jobs wait for free slots and
              available memory. Low memory limits the first job to one slot. The
              reserve is capped at half of RAM.
            </p>
            <p>
              RunnerDeck sets Cargo and Rust test parallelism for each job.
              Explicit step settings can override these values. Off releases
              waiting jobs and removes RunnerDeck’s start hook setting.
            </p>
          </details>
          {report.tasks.length === 0 && <p>No managed jobs active.</p>}
          {report.tasks
            .filter((t) => t.threads)
            .map((t) => (
              <div className="perf-line perf-worker" key={t.slot}>
                <span>{t.runner}</span>
                <span>
                  {t.threads} slots · {t.seconds}s running
                </span>
              </div>
            ))}
          <LocalQueueSection manager={manager} hideEmpty />
          {report.history.length > 0 && (
            <details>
              <summary>Managed job history ({report.history.length})</summary>
              <table>
                <thead>
                  <tr>
                    <th>Runner / exit</th>
                    <th>Slots</th>
                    <th>Wait</th>
                    <th>Run</th>
                    <th>Peak CPU</th>
                    <th>Peak RAM</th>
                  </tr>
                </thead>
                <tbody>
                  {report.history.map((t, i) => (
                    <tr key={i}>
                      <td>
                        {t.runner}
                        {t.code !== null && " / " + t.code}
                        {t.started > 0 && (
                          <>
                            <br />
                            <small>
                              {new Date(t.started * 1000).toLocaleString()}
                            </small>
                          </>
                        )}
                      </td>
                      <td>{t.threads}</td>
                      <td>{t.wait}s</td>
                      <td>{t.seconds}s</td>
                      <td>{t.cpu ? Math.round(t.cpu) + "%" : "—"}</td>
                      <td>
                        {t.peak ? Math.ceil(t.peak / 2 ** 20) + " MiB" : "—"}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <small>
                Newest first · sampled every 3 seconds · 100% CPU equals one
                logical core
              </small>
            </details>
          )}
        </>
      )}
    </section>
  );
}
