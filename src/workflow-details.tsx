import { useState, useMemo } from "react";
import { invoke, message } from "./api";
import { Button } from "./ui";
import type { Report } from "./workflow-scan";
import { match } from "./workflow-match";

type Observation = {
  run: string;
  name: string;
  labels?: string[];
  date: string;
  branch: string;
};
export function WorkflowDetails({
  repo,
  report,
  machine,
  labels,
}: {
  repo: string;
  report: Report;
  machine: string[];
  labels: string[];
}) {
  const [limit, setLimit] = useState(0);
  const [recent, setRecent] = useState<Observation[]>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const rows = useMemo(() => {
    const have = machine.length ? [...machine, ...labels] : undefined;
    return report.jobs
      .slice(0, limit)
      .map((job) => ({ job, ...match(job, have) }));
  }, [report.jobs, limit, machine, labels]);
  const load = async () => {
    setLoading(true);
    setError("");
    try {
      setRecent(await invoke<Observation[]>("recent_jobs", { repo }));
    } catch (e) {
      setError(message(e));
    } finally {
      setLoading(false);
    }
  };
  return (
    <div className="stack gap-2 small wrap">
      <details onToggle={(e) => setLimit(e.currentTarget.open ? 40 : 0)}>
        <summary>
          Workflow sources · {report.branch} @ {report.sha.slice(0, 7)} ·{" "}
          {report.count} files
        </summary>
        {rows.map(({ job, status }, i) => (
          <div className="stack gap-1" key={i}>
            <Button
              small
              variant="quiet"
              onClick={() =>
                invoke("open_workflow", {
                  repo,
                  sha: report.sha,
                  file: job.file,
                  line: job.line,
                }).catch((e) => setError(message(e)))
              }
            >
              {job.file}#{job.line} · {job.name} ↗
            </Button>
            {job.variant && <span className="code-small">{job.variant}</span>}
            <span>
              {job.group && "Group " + job.group + " · "}
              {job.labels.join(" + ")} · {status}
            </span>
          </div>
        ))}
        {limit < report.jobs.length && (
          <Button small onClick={() => setLimit((n) => n + 40)}>
            More jobs
          </Button>
        )}
      </details>
      <details>
        <summary>Recent job labels</summary>
        <p>Up to 100 jobs from each of the last three runs.</p>
        <Button small busy={loading} onClick={load}>
          Load recent jobs
        </Button>
        {recent?.length === 0 && <p>No jobs found</p>}
        {recent?.map((j, i) => (
          <div key={i}>
            <Button
              small
              variant="quiet"
              onClick={() =>
                invoke("open_run", { repo, run: j.run }).catch((e) =>
                  setError(message(e)),
                )
              }
            >
              {j.name} · {j.branch} · {j.date?.slice(0, 10)} ↗
            </Button>{" "}
            {j.labels?.join(", ")}
          </div>
        ))}
      </details>
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
