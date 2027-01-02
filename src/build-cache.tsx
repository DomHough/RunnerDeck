import { useState } from "react";
import { invoke, type Runner } from "./api";

type Report = {
  dependencies: boolean;
  compiler: boolean;
  available: boolean;
  limit: number;
  path: string;
  bytes: number | null;
  stats: { hits: number; misses: number } | null;
};

export function BuildCache({
  runner,
  size,
}: {
  runner: Runner;
  size: (bytes: number) => string;
}) {
  const [report, setReport] = useState<Report>();
  const [dependencies, setDependencies] = useState(false);
  const [compiler, setCompiler] = useState(false);
  const [limit, setLimit] = useState("10");
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [message, setMessage] = useState("");
  const run = async (action: "inspect" | "save" | "measure" | "clear") => {
    setBusy(true);
    setConfirm(false);
    setMessage("");
    try {
      const result = await invoke<Report>("build_cache", {
        id: runner.id,
        expected: runner.identity,
        request:
          action === "save"
            ? {
                action,
                dependencies,
                compiler,
                limit: compiler ? Number(limit) : 10,
              }
            : { action },
      });
      setReport(result);
      if (action === "save" || action === "inspect") {
        setDependencies(result.dependencies);
        setCompiler(result.compiler);
        setLimit(String(result.limit));
      }
      if (action === "save")
        setMessage("Saved. Changes apply on the next start.");
      if (action === "clear") setMessage("Shared cache cleared.");
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  };
  const stats = report?.stats;
  const total = stats ? stats.hits + stats.misses : 0;
  return (
    <details
      className="completion-hook build-cache"
      onToggle={(e) => {
        if (e.currentTarget.open && !report && !busy) void run("inspect");
      }}
    >
      <summary>
        <strong>Shared build cache</strong>
        {report &&
          (report.dependencies || report.compiler ? " · Enabled" : " · Off")}
      </summary>
      <p className="soft">
        Share only between trusted runners for {runner.repo}. Jobs can change
        shared files, including Cargo configuration and credentials. Checkouts
        and build outputs stay separate.
      </p>
      {report && (
        <>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void run("save");
            }}
          >
            <fieldset disabled={busy || runner.running}>
              <label>
                <input
                  type="checkbox"
                  checked={dependencies}
                  onChange={(e) => setDependencies(e.target.checked)}
                />{" "}
                Share Cargo home and npm cache
              </label>
              <label>
                <input
                  type="checkbox"
                  checked={compiler}
                  disabled={!report.available && !compiler}
                  onChange={(e) => setCompiler(e.target.checked)}
                />{" "}
                Share Rust compiler cache (sccache)
              </label>
              {!report.available && (
                <span className="soft">
                  Install sccache and reopen Storage to enable compiler caching.
                </span>
              )}
              {compiler && (
                <div className="storage-controls">
                  <label>
                    Compiler limit{" "}
                    <input
                      type="number"
                      min="1"
                      max="100000"
                      required
                      value={limit}
                      onChange={(e) => setLimit(e.target.value)}
                    />{" "}
                    GiB
                  </label>
                  <span className="soft">
                    Old entries are evicted automatically.
                  </span>
                </div>
              )}
              <div>
                <button
                  className="rd-btn rd-btn-secondary"
                  disabled={compiler && !report.available}
                >
                  Save cache settings
                </button>
              </div>
            </fieldset>
          </form>
          <p className="soft">
            {runner.running && "Stop this runner before saving. "}Stop all
            participating runners before changing the repository limit or
            clearing the cache.
          </p>
          <p className="code soft">{report.path}</p>
          {report.bytes != null && (
            <p>
              Shared storage · {size(report.bytes)}
              {stats && total > 0 ? (
                <>
                  {" "}
                  · {Math.round((100 * stats.hits) / total)}% hits ·{" "}
                  {stats.hits} compilations avoided this server session
                </>
              ) : report.compiler ? (
                " · No compiler statistics yet"
              ) : (
                ""
              )}
            </p>
          )}
          {confirm && (
            <p role="alert">
              Delete cached dependencies and compiler entries for all runners
              sharing {runner.repo}? Workspaces and settings will stay in place.
            </p>
          )}
          <div className="storage-controls">
            <button
              className="rd-btn rd-btn-secondary"
              disabled={busy}
              onClick={() => void run("measure")}
            >
              Measure shared cache
            </button>
            {confirm && (
              <button
                className="rd-btn rd-btn-secondary"
                onClick={() => setConfirm(false)}
              >
                Cancel
              </button>
            )}
            <button
              className="rd-btn rd-btn-secondary"
              disabled={busy || runner.running}
              onClick={() => (confirm ? void run("clear") : setConfirm(true))}
            >
              {confirm ? "Confirm clear" : "Clear shared cache"}
            </button>
          </div>
        </>
      )}
      {(busy || message) && (
        <p role="status">{busy ? "Checking cache…" : message}</p>
      )}
    </details>
  );
}
