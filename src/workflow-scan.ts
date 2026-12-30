import { invoke, type Requirement } from "./api";
import type { AccountSession } from "./session";
import type { Analysis } from "./workflowAnalysis";
import { groupRequirements } from "./workflow-match";
type Sources = {
  branch: string;
  sha: string;
  files: Record<string, string>;
  warnings: string[];
};
export type Report = Analysis & {
  branch: string;
  sha: string;
  items: Requirement[];
  at: number;
};
function parse(files: Sources["files"]) {
  return new Promise<Analysis>((resolve, reject) => {
    const worker = new Worker(
      new URL("./workflow.worker.ts", import.meta.url),
      { type: "module" },
    );
    const stop = () => {
      clearTimeout(timeout);
      worker.terminate();
    };
    const timeout = setTimeout(() => {
      stop();
      reject(Error("Workflow analysis timed out"));
    }, 8000);
    worker.onmessage = ({ data }) => {
      stop();
      resolve(data);
    };
    worker.onerror = () => {
      stop();
      reject(Error("Could not analyze workflows"));
    };
    worker.postMessage(files);
  });
}

async function scan(repo: string, previous?: Report): Promise<Report> {
  const known = previous && !previous.warnings.length ? previous.sha : null;
  const { branch, sha, files, warnings } = await invoke<Sources>(
    "workflow_sources",
    { repo, known },
  );
  if (previous && known === sha) return { ...previous, branch, at: Date.now() };
  const parsed: Analysis = Object.keys(files).length
    ? await parse(files)
    : { count: 0, jobs: [], warnings: [] };
  return {
    ...parsed,
    branch,
    sha,
    at: Date.now(),
    warnings: [...warnings, ...parsed.warnings],
    items: groupRequirements(parsed),
  };
}

export function requestScan(session: AccountSession, repo: string) {
  const { workflows, scans } = session;
  const pending = scans.get(repo);
  if (pending) return pending;
  const request = scan(repo, workflows.get(repo))
    .then((report) => {
      workflows.delete(repo);
      if (workflows.size >= 8) workflows.delete(workflows.keys().next().value!);
      workflows.set(repo, report);
      return report;
    })
    .finally(() => scans.delete(repo));
  scans.set(repo, request);
  return request;
}
