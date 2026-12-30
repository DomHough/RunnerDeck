import type { Job, Analysis } from "./workflowAnalysis";
import type { Requirement } from "./api";
const platform = new Set([
  "linux",
  "windows",
  "macos",
  "x64",
  "arm",
  "arm64",
  "x86",
  "self-hosted",
]);
const hosted =
  /^(ubuntu|macos|windows)-(latest|slim|\d+(?:\.\d+)?)(?:-[\w.-]+)?$/i;
export function match(job: Job, labels?: string[]) {
  const names = job.labels.map((s) => s.toLowerCase());
  const missing: string[] = [];
  const result = (status: string) => ({ status, missing });
  if (job.reason) return result(job.reason);
  if (job.group) return result("Group access unverified");
  if (names.some((s) => hosted.test(s)))
    return result(
      names.length === 1 ? "GitHub-hosted" : "Mixed hosted selector",
    );
  const have = new Set(labels?.map((s) => s.toLowerCase()));
  if (!names.includes("self-hosted") && !names.every((n) => have.has(n)))
    return result("Unclassified target");
  if (!labels) return result("Runner labels unavailable");
  const absent = job.labels.filter((label) => !have.has(label.toLowerCase()));
  if (absent.some((s) => platform.has(s.toLowerCase())))
    return result("Platform or default label mismatch");
  if (
    absent.some(
      (s) => s.length > 256 || !/^[-a-z0-9_. ]+$/i.test(s) || s.trim() !== s,
    )
  )
    return result("Unsupported label");
  missing.push(
    ...new Map(absent.map((label) => [label.toLowerCase(), label])).values(),
  );
  return result(
    missing.length ? "Missing " + missing.join(", ") : "Labels match",
  );
}

// Aggregate jobs once for the repository and runner summaries. Detailed
// variants and their source locations remain available in the same report.
export function groupRequirements({ jobs }: Analysis): Requirement[] {
  const grouped = new Map<string, Requirement>();
  for (const job of jobs) {
    if (job.reason === "Reusable workflow") continue;
    const known = !job.reason && !job.group;
    if (known && job.labels.length && job.labels.every((s) => hosted.test(s)))
      continue;
    const labels = new Map<string, string>();
    if (known)
      for (const label of job.labels) labels.set(label.toLowerCase(), label);
    const key = JSON.stringify([job.file, known, [...labels.keys()].sort()]);
    const item = grouped.get(key) ?? {
      file: job.file,
      name: job.workflow ?? ".github/workflows/" + job.file,
      known,
      jobs: [] as string[],
      labels: [...labels.values()],
    };
    if (!item.jobs.includes(job.name)) item.jobs.push(job.name);
    grouped.set(key, item);
  }
  return [...grouped.values()];
}
