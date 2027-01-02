import { ChartPair } from "./ChartInspector";
import { UsageChart, type Reading } from "./UsageChart";
import {
  JobCharts,
  TimeRange,
  percent,
  ram,
  gib,
  type Trace,
} from "./JobCharts";
import { ResourceManager } from "./ResourceManager";
import { useVisible } from "./visibility";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Worker = {
  step?: string | null;
  id: string | null;
  seconds: number;
  pid: number;
  started: number;
  processes: number;
  cpu: number;
  memory: number;
};
type Sample = Reading & {
  cores: number;
  total: number;
  swap: number;
  workers: Worker[];
  recording_error?: string;
};
type Job = {
  trace?: Trace;
  id: string;
  seconds: number;
  start: number;
  outcome: string;
};
const started = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

function elapsed(seconds: number) {
  const mins = Math.floor(seconds / 60);
  return mins >= 60
    ? `${Math.floor(mins / 60)}h ${mins % 60}m`
    : `${mins}m ${seconds % 60}s`;
}
const preference = "runnerdeck.workerTarget";
const profileKey = "runnerdeck.capacityProfile";

const identity = (worker: Worker) => worker.pid + "-" + worker.started;

function WorkerRow({
  worker,
  points,
  end,
  minutes,
}: {
  minutes: number;
  worker: Worker;
  points: Reading[];
  end: number;
}) {
  const [expanded, setExpanded] = useState(false);
  const last = points.at(-1);
  if (!last) return null;
  const live = last.at === end;
  const name = worker.id ?? "Unmapped worker";
  return (
    <tbody>
      <tr>
        <td>
          <button
            className="worker-toggle"
            aria-expanded={expanded}
            aria-label={`Charts for ${name}, PID ${worker.pid}`}
            onClick={() => setExpanded(!expanded)}
          >
            <span aria-hidden="true">{expanded ? "▾" : "▸"}</span>
            <span>
              {name} <small>PID {worker.pid}</small>
            </span>
          </button>
        </td>
        {live ? (
          <>
            <td>{worker.processes}</td>
            <td>{percent(worker.cpu)}</td>
            <td>{ram(worker.memory)}</td>
            <td>{elapsed(worker.seconds)}</td>
          </>
        ) : (
          <td colSpan={4}>
            <small>
              Last seen {elapsed(Math.round((end - last.at) / 1000))} ago
            </small>
          </td>
        )}
      </tr>
      {expanded && (
        <tr>
          <td colSpan={5}>
            <JobCharts
              trace={worker}
              recent={points}
              until={end}
              live={live}
              minutes={minutes}
            />
          </td>
        </tr>
      )}
    </tbody>
  );
}

function Workers({
  samples,
  end,
  minutes,
}: {
  samples: Sample[];
  end: number;
  minutes: number;
}) {
  const series = new Map<string, { worker: Worker; points: Reading[] }>();
  for (const sample of samples) {
    for (const worker of sample.workers) {
      const key = identity(worker);
      const points = series.get(key)?.points ?? [];
      points.push({
        at: sample.at,
        cpu: worker.cpu,
        memory: worker.memory,
        step: worker.step,
      });
      series.set(key, { worker, points });
    }
  }
  if (!series.size)
    return <p>No worker processes detected. Idle listeners are excluded.</p>;
  const ordered = Array.from(series.values()).sort(
    (a, b) =>
      (b.points.at(-1)?.at ?? 0) - (a.points.at(-1)?.at ?? 0) ||
      b.worker.seconds - a.worker.seconds,
  );
  return (
    <>
      <table className="workers">
        <thead>
          <tr>
            <th>Runner / PID</th>
            <th>Processes</th>
            <th>CPU</th>
            <th>RAM</th>
            <th>Elapsed</th>
          </tr>
        </thead>
        {ordered.map((row) => (
          <WorkerRow
            key={identity(row.worker)}
            {...row}
            end={end}
            minutes={minutes}
          />
        ))}
      </table>
      <small>
        Includes child processes. Worker CPU shows 100% per logical core. RAM
        sums resident memory and can count shared pages twice.
      </small>
    </>
  );
}

function JobRow({ job }: { job: Job }) {
  const [open, setOpen] = useState(false);
  return (
    <tbody>
      <tr>
        <td>
          {job.trace ? (
            <button
              className="worker-toggle"
              aria-expanded={open}
              aria-label={`Recorded charts for ${job.id}, PID ${job.trace.pid}`}
              onClick={() => setOpen(!open)}
            >
              <span aria-hidden="true">{open ? "▾" : "▸"}</span>
              <span>
                {job.id} <small>PID {job.trace.pid}</small>
              </span>
            </button>
          ) : (
            job.id
          )}
        </td>
        <td>{started.format(job.start * 1000)}</td>
        <td>{elapsed(job.seconds)}</td>
        <td data-outcome={job.outcome}>{job.outcome}</td>
      </tr>
      {open && job.trace && (
        <tr>
          <td colSpan={4}>
            <JobCharts
              trace={job.trace}
              until={(job.start + job.seconds) * 1000}
            />
          </td>
        </tr>
      )}
    </tbody>
  );
}

export function Performance({ ids }: { ids: string[] }) {
  const [minutes, setMinutes] = useState(2);
  const [points, setPoints] = useState<Sample[]>([]);
  const sample = points.at(-1);
  const [history, setHistory] = useState<Job[]>();
  const [error, setError] = useState("");
  const [target, setTarget] = useState(() => {
    const n = Number(localStorage.getItem(preference));
    return Number.isInteger(n) && n > 0 && n <= 32 ? n : 1;
  });
  const [dedicated, setDedicated] = useState(
    () => localStorage.getItem(profileKey) === "dedicated",
  );
  const [filter, setFilter] = useState("");
  const key = JSON.stringify(ids);
  const visible = useVisible();
  useEffect(() => {
    if (!visible) return;
    let closed = false;
    let timer: ReturnType<typeof setTimeout>;
    let lastHistory = 0;
    let workers = "";
    const args = { ids: JSON.parse(key) };
    async function poll() {
      try {
        const samples = await invoke<Sample[]>("performance_snapshot", {
          ...args,
          minutes,
        });
        if (closed) return;
        setPoints(samples);
        const next = samples.at(-1);
        if (!next) return;
        const active = JSON.stringify(next.workers.map(identity));
        if (workers !== active || Date.now() - lastHistory >= 30000) {
          const recent = await invoke<Job[]>("performance_history", args);
          if (closed) return;
          setHistory(recent);
          workers = active;
          lastHistory = Date.now();
        }
        setError("");
      } catch (e) {
        if (!closed) setError(String(e));
      } finally {
        if (!closed) timer = setTimeout(poll, 3000);
      }
    }
    void poll();
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }, [key, visible, minutes]);

  const count = sample?.workers.length ?? 0;
  const cores = sample?.cores ?? 1;
  const budget = Math.max(1, dedicated ? cores - 1 : Math.floor(cores / 2));
  const jobs = Math.max(target, count);
  const slots = Math.max(1, Math.floor(budget / jobs));
  const runner = ids.includes(filter) ? filter : "";
  const rows = history?.filter((job) => !runner || job.id === runner);
  return (
    <div className="perf">
      {error && (
        <div role="alert" className="error-banner">
          Refresh failed. Values may be stale. {error}
        </div>
      )}
      {!sample ? (
        <p>Reading this machine…</p>
      ) : (
        <>
          {sample.recording_error && (
            <div role="alert" className="error-banner">
              Worker recording failed. {sample.recording_error}
            </div>
          )}
          <div className="perf-line chart-range">
            <b>Machine usage</b>
            <TimeRange minutes={minutes} select={setMinutes} />
          </div>
          <ChartPair points={points} end={sample.at} span={minutes * 60000}>
            <UsageChart
              minutes={minutes}
              points={points}
              metric="cpu"
              maximum={100}
              format={percent}
            />
            <UsageChart
              minutes={minutes}
              points={points}
              metric="memory"
              maximum={sample.total}
              format={gib}
            />
          </ChartPair>
          <div className="perf-stats">
            <span>{cores} logical cores</span>
            <span>
              Swap in use <b>{gib(sample.swap)}</b>
            </span>
            <span>
              Active jobs <b>{count}</b>
            </span>
          </div>
          <div className="perf-line">
            <h3>Workers</h3>
            <small>Expand a worker for charts · Updates every 3 seconds</small>
          </div>
          <Workers samples={points} end={sample.at} minutes={minutes} />
          <ResourceManager />
          <details className="perf-plan manual">
            <summary>
              <b>Manual tuning guide</b> · Cargo calculator only
            </summary>
            <p>
              Estimate build threads per job. These settings only change this
              estimate.
            </p>
            <div className="perf-line">
              <div className="perf-controls">
                <label>
                  Machine{" "}
                  <select
                    value={dedicated ? "dedicated" : "shared"}
                    onChange={(e) => {
                      setDedicated(e.target.value === "dedicated");
                      localStorage.setItem(profileKey, e.target.value);
                    }}
                  >
                    <option value="shared">Shared</option>
                    <option value="dedicated">Dedicated</option>
                  </select>
                </label>
                <label>
                  Job target{" "}
                  <select
                    value={target}
                    onChange={(e) => {
                      setTarget(Number(e.target.value));
                      localStorage.setItem(preference, e.target.value);
                    }}
                  >
                    {Array.from({ length: 32 }, (_, i) => (
                      <option key={i} value={i + 1}>
                        {i + 1}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
            </div>
            {count > target && (
              <strong role="status">
                {count - target} over your manual target.
              </strong>
            )}
            <p>
              Suggested setting · <code>CARGO_BUILD_JOBS={slots}</code> per job.{" "}
              {dedicated
                ? "Dedicated mode reserves one logical core when possible."
                : "Shared mode budgets half the logical cores for builds."}{" "}
              Calculated for {jobs} {jobs === 1 ? "job" : "jobs"}.
            </p>
          </details>
        </>
      )}
      <div className="perf-line">
        <h3>Recent jobs</h3>
        <small>Expand a recorded job for charts · Local time</small>
      </div>
      {ids.length > 1 && (
        <select
          aria-label="Filter job history"
          value={runner}
          onChange={(e) => setFilter(e.target.value)}
        >
          <option value="">All runners</option>
          {ids.map((id) => (
            <option value={id} key={id}>
              {id}
            </option>
          ))}
        </select>
      )}
      {rows?.length ? (
        <table>
          <thead>
            <tr>
              <th>Runner</th>
              <th>Started</th>
              <th>Duration</th>
              <th>Result</th>
            </tr>
          </thead>
          {rows.map((job) => (
            <JobRow
              key={
                job.trace
                  ? job.trace.started + "-" + job.trace.pid
                  : job.id + job.start
              }
              job={job}
            />
          ))}
        </table>
      ) : (
        <p>
          {history
            ? "No completed jobs or recordings yet."
            : "Reading job history…"}
        </p>
      )}
    </div>
  );
}
