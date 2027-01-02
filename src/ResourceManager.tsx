import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useVisible } from "./visibility";

type Task = {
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

export function ResourceManager() {
  const [report, setReport] = useState<Report>();
  const [summary, setSummary] = useState<Report["hooks"]>();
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
          setError("");
        }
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
  }, [visible, saving]);
  async function save(profile: Profile) {
    setSaving(true);
    try {
      const saved = await invoke<Report>("resource_manager", { profile });
      setReport(saved);
      setSummary(saved.hooks);
      setError("");
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }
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
              onChange={(e) => void save(e.target.value as Profile)}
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
                onClick={() => void save(report.profile)}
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
          {report.tasks.map((t) => (
            <div className="perf-line perf-worker" key={t.slot}>
              <span>{t.runner}</span>
              <span>
                {t.threads
                  ? t.threads + " slots · " + t.seconds + "s running"
                  : "Waiting for capacity · " + t.wait + "s"}
              </span>
            </div>
          ))}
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
