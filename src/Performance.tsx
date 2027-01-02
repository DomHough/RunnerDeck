import { ResourceManager } from "./ResourceManager";
import { useVisible } from "./visibility";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Worker = { id: string | null; seconds: number };
type Sample = {
  cores: number;
  cpu: number;
  memory: number;
  total: number;
  swap: number;
  workers: Worker[];
};
type Job = Worker & { start: number; outcome: string };
const started = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});
const gib = (bytes: number) => (bytes / 2 ** 30).toFixed(1) + " GiB";
function elapsed(seconds: number) {
  const mins = Math.floor(seconds / 60);
  return mins >= 60
    ? `${Math.floor(mins / 60)}h ${mins % 60}m`
    : `${mins}m ${seconds % 60}s`;
}
const preference = "runnerdeck.workerTarget";
const profileKey = "runnerdeck.capacityProfile";

export function Performance({ ids }: { ids: string[] }) {
  const [sample, setSample] = useState<Sample>();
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
        const next = await invoke<Sample>("performance_snapshot", args);
        if (closed) return;
        setSample(next);
        const active = JSON.stringify(next.workers.map((w) => w.id));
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
  }, [key, visible]);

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
          <div className="perf-cards">
            <div>
              CPU<strong>{Math.round(sample.cpu)}%</strong>
              {sample.cores} logical cores
            </div>
            <div>
              Memory<strong>{gib(sample.memory)}</strong>of {gib(sample.total)}
            </div>
            <div>
              Swap in use<strong>{gib(sample.swap)}</strong>System-wide
            </div>
            <div>
              Active jobs<strong>{count}</strong>Across this machine
            </div>
          </div>
          <div className="perf-line">
            <h3>Live workers</h3>
            <small>Updates every 3 seconds</small>
          </div>
          {sample.workers.map((w, i) => (
            <div className="perf-line perf-worker" key={i}>
              <span>
                <i className="dot online" /> {w.id ?? "Unmapped worker"}
              </span>
              <time>{elapsed(w.seconds)}</time>
            </div>
          ))}
          {!count && (
            <p>No worker processes detected. Idle listeners are excluded.</p>
          )}
          <ResourceManager />
          <div className="perf-plan">
            <div className="perf-line">
              <h3>Manual tuning guide</h3>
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
                {count - target} over target. Builds may compete for CPU and
                memory.
              </strong>
            )}
            <p>
              For Rust builds, try <code>CARGO_BUILD_JOBS={slots}</code> per
              job.{" "}
              {dedicated
                ? "Dedicated mode reserves one logical core when possible."
                : "Shared mode budgets half the logical cores for builds."}{" "}
              The estimate allows for {jobs} {jobs === 1 ? "job" : "jobs"} and
              rounds down to at least one slot each.
            </p>
            <p>This local guide leaves scheduling and workflows unchanged.</p>
          </div>
        </>
      )}
      <div className="perf-line">
        <h3>Recent jobs</h3>
        <small>Up to 5 per runner · local time</small>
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
          <tbody>
            {rows.map((job, i) => (
              <tr key={i}>
                <td>{job.id}</td>
                <td>{started.format(job.start * 1000)}</td>
                <td>{elapsed(job.seconds)}</td>
                <td data-outcome={job.outcome}>{job.outcome}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <p>
          {history
            ? "No completed jobs found in recent local diagnostics."
            : "Reading job history…"}
        </p>
      )}
    </div>
  );
}
