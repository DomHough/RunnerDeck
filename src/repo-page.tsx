import { RepositorySettings } from "./cache-settings";
import { QueueSection } from "./QueueSection";
import { LocalQueue } from "./ResourceManager";
import { useMemo } from "react";
import { useHistoryLinks } from "./activity";
import {
  invoke,
  labelsOf,
  message,
  sameLabel,
  stateOf,
  type Finished,
  type Requirement,
  type Runner,
} from "./api";
import { check, machineWords, useWorkflows } from "./labels";
import {
  HeldRow,
  oldestFirst,
  QueueRow,
  sortQueue,
  QueueClock,
  type QueueContext,
  type QueueState,
} from "./queue";
import { between, join, span } from "./time";
import { Button, Icon, JobTape, RESULTS, Status } from "./ui";

const failures = (jobs: Finished[]) =>
  jobs.filter((job) => RESULTS[job.result] === "fail").length;
/** The middle value, so one very slow job doesn't skew it. */
function typical(values: (number | undefined)[]) {
  const known = values
    .filter((value): value is number => value !== undefined)
    .sort((a, b) => a - b);
  return known.length ? span(known[Math.floor(known.length / 2)]!) : "–";
}
const length = (job: Finished) => between(job.started, job.at);
const and = (names: string[]) =>
  names.length > 1
    ? `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`
    : names[0];

type Flow = {
  name: string;
  file: string;
  who: string;
  problem: string;
  /** Some labels are only decided when it runs. */
  unsure: boolean;
};
/** Who can take a workflow's jobs. A file can ask for several sets of labels. */
function flowsOf(
  items: Requirement[],
  runners: Runner[],
  machine: string[],
): Flow[] {
  const grouped = new Map<string, Requirement[]>();
  for (const item of items) {
    const sets = grouped.get(item.file) ?? [];
    sets.push(item);
    grouped.set(item.file, sets);
  }
  const candidates = runners.map((r) => ({ r, labels: labelsOf(r) }));
  return [...grouped].map(([file, sets]) => {
    const able = new Set<string>();
    let problem = "";
    let unsure = false;
    for (const item of sets) {
      if (!item.known) {
        unsure = true;
        continue;
      }
      const tries = candidates
        .map(({ r, labels }) => ({ r, need: check(item, machine, labels) }))
        .sort((a, b) => a.need.missing.length - b.need.missing.length);
      const can = tries.filter(({ need }) => need.ok);
      can.forEach(({ r }) => able.add(r.name));
      if (can.length) continue;
      const near = tries[0]?.need;
      problem ||= !near
        ? "No runner here"
        : near.wrong.length
          ? machineWords(near.wrong)
          : `Missing ${and(near.missing)}`;
    }
    const { name } = sets[0]!;
    return {
      name: name === `.github/workflows/${file}` ? file : name,
      file,
      who: [...able].join(", "),
      problem: problem && able.size ? `Some jobs: ${problem}` : problem,
      unsure,
    };
  });
}

export function RepoPage({
  repo,
  queue,
  context,
  signedIn,
  onNew,
  onShow,
  onError,
}: {
  repo: string;
  queue: QueueState;
  context: QueueContext;
  signedIn: boolean;
  onNew: () => void;
  onShow: (runner: Runner) => void;
  onError: (error: string) => void;
}) {
  const all = useMemo(
    () => context.runners.filter((r) => sameLabel(r.repo, repo)),
    [context.runners, repo],
  );
  const ready = useMemo(() => all.filter((r) => r.registered), [all]);
  useHistoryLinks(ready, signedIn);
  const workflows = useWorkflows(repo, signedIn);
  const recent = all
    .flatMap((r) => r.recent)
    .sort((a, b) => a.at.localeCompare(b.at));
  const waits = recent.map((job) => between(job.link?.queued, job.started));
  const longest = Math.max(
    ...waits.filter((wait): wait is number => wait !== undefined),
  );
  const working = all.filter((r) => r.running && r.current_job).length;
  const { stuck, waiting } = sortQueue(
    queue.queue?.jobs.filter((job) => sameLabel(job.repo, repo)),
    context,
  );
  const held =
    queue.queue?.held.filter((item) => sameLabel(item.repo, repo)) ?? [];
  const unchecked =
    queue.error ||
    queue.queue?.failed.find(([other]) => sameLabel(other, repo))?.[1];
  const named = useMemo(
    () => flowsOf(workflows.items ?? [], ready, context.machine),
    [workflows.items, ready, context.machine],
  );
  // GitHub names a job's workflow. Ones that aren't among the files ran from another branch, or are gone.
  const fullName = (flow: Flow) =>
    flow.name === flow.file ? `.github/workflows/${flow.file}` : flow.name;
  const others = [
    ...new Set(recent.flatMap((job) => job.link?.workflow || [])),
  ].filter((name) => !named.some((flow) => fullName(flow) === name));
  const flows = [
    ...named.map((flow) => ({ ...flow, key: fullName(flow) })),
    ...others.map((name) => ({
      key: name,
      name: name.replace(".github/workflows/", ""),
      file: "",
      who: "",
      problem: "",
      unsure: false,
    })),
  ];
  const unmatched = recent.filter((job) => !job.link).length;
  const open = (command: string, args: Record<string, string>) =>
    void invoke(command, args).catch((e) => onError(message(e)));
  return (
    <main className="page scroll">
      <div className="queue">
        <header className="runner-head">
          <div className="stack gap-1">
            <h1 className="runner-title wrap">{repo}</h1>
            <span className="small soft">
              {join(
                all.length === 1 ? "1 runner" : `${all.length} runners`,
                working > 0 && `${working} on a job`,
              )}
            </span>
          </div>
          <div className="row gap-2">
            <RepositorySettings
              key={JSON.stringify(ready.map((r) => [r.id, r.identity]).sort())}
              runners={ready}
            />
            <Button icon="external" onClick={() => open("open_repo", { repo })}>
              Open in GitHub
            </Button>
            <Button icon="plus" onClick={onNew}>
              New runner here
            </Button>
          </div>
        </header>
        <div className="repo-facts">
          <section>
            <h2 className="label">
              <span className="ink">
                {all.reduce((sum, r) => sum + r.jobs, 0)}
              </span>{" "}
              jobs completed
            </h2>
            <JobTape
              jobs={recent.slice(-24)}
              total={all.reduce((sum, r) => sum + r.jobs, 0)}
            />
          </section>
          <section>
            <h2 className="label">Typical job</h2>
            <span className="fact">{typical(recent.map(length))}</span>
            <span className="small soft">Half take less, half take more</span>
          </section>
          <section>
            <h2 className="label">Typical wait</h2>
            <span className="fact">{typical(waits)}</span>
            <span className="small soft">
              {longest >= 0
                ? `Longest was ${span(longest)}`
                : "Known for jobs found on GitHub"}
            </span>
          </section>
        </div>
        <LocalQueue repo={repo} />
        <QueueClock active={stuck.length + waiting.length + held.length > 0}>
          <QueueSection
            title="Queue"
            items={[...stuck, ...waiting, ...oldestFirst(held)]}
            note={
              <span className="small soft wrap" role="status">
                {!signedIn
                  ? "Connect GitHub to see waiting jobs."
                  : unchecked
                    ? `Couldn’t check for waiting jobs. ${unchecked}`
                    : !queue.queue
                      ? "Checking GitHub…"
                      : join(
                          waiting.length > 0 && `${waiting.length} waiting`,
                          stuck.length > 0 && `${stuck.length} can’t run yet`,
                          held.length > 0 &&
                            `${held.length} held by ${held.length === 1 ? "its" : "their"} workflow`,
                        ) || "No jobs are waiting on GitHub."}
              </span>
            }
          >
            {(entry) =>
              "job" in entry ? (
                <QueueRow
                  key={entry.job.link.url}
                  entry={entry}
                  busy={context.busy}
                  onOpen={(url) => open("open_job", { url })}
                />
              ) : (
                <HeldRow
                  key={entry.link.url}
                  item={entry}
                  runners={context.runners}
                  onOpen={(url) => open("open_job", { url })}
                />
              )
            }
          </QueueSection>
        </QueueClock>
        {all.length > 0 && (
          <section className="queue-part">
            <h2 className="heading">Runners</h2>
            <table className="table">
              <thead>
                <tr>
                  <th scope="col">Runner</th>
                  <th scope="col">Labels you added</th>
                  <th scope="col" className="num">
                    Jobs completed
                  </th>
                  <th scope="col" className="num">
                    Failed lately
                  </th>
                </tr>
              </thead>
              <tbody>
                {all.map((r) => (
                  <tr key={r.id}>
                    <td>
                      <button
                        type="button"
                        className="table-link code"
                        onClick={() => onShow(r)}
                      >
                        {r.name}
                      </button>
                      <Status state={stateOf(r)} job={r.current_job} />
                    </td>
                    <td className="code-small">
                      {labelsOf(r).join(", ") || "None"}
                    </td>
                    <td className="num">{r.jobs}</td>
                    <td className="num">
                      {r.recent.length
                        ? `${failures(r.recent)} of ${r.recent.length}`
                        : "–"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        )}
        <section className="queue-part">
          <div className="queue-title">
            <h2 className="heading">Workflows</h2>
            {signedIn && (
              <Button onClick={workflows.retry} busy={workflows.loading}>
                Refresh
              </Button>
            )}
            <span className="small soft wrap" role="status">
              {!signedIn
                ? "Connect GitHub to see which runners can take them."
                : workflows.error
                  ? `Couldn’t read the workflows. ${workflows.error}`
                  : workflows.loading
                    ? "Reading the workflows…"
                    : flows.length
                      ? `Counts cover the last 100 jobs of each runner.${unmatched ? ` ${unmatched} couldn’t be matched to a workflow.` : ""}`
                      : "None uses self-hosted runners yet."}
            </span>
          </div>
          {flows.length > 0 && (
            <table className="table">
              <thead>
                <tr>
                  <th scope="col">Workflow</th>
                  <th scope="col">Runners that can take it</th>
                  <th scope="col" className="num">
                    Jobs
                  </th>
                  <th scope="col" className="num">
                    Failed
                  </th>
                  <th scope="col" className="num">
                    Typical time
                  </th>
                </tr>
              </thead>
              <tbody>
                {flows.map((flow) => {
                  const jobs = recent.filter(
                    (job) => job.link?.workflow === flow.key,
                  );
                  const failed = failures(jobs);
                  return (
                    <tr key={flow.file || flow.key}>
                      <td>
                        <span className="table-name">{flow.name}</span>
                        {flow.file && flow.file !== flow.name && (
                          <span className="code-small soft">{flow.file}</span>
                        )}
                      </td>
                      <td>
                        {flow.who && (
                          <span className="code-small">{flow.who}</span>
                        )}
                        {flow.problem && (
                          <span className="table-warn">
                            <span className="warn-mark">
                              <Icon name="warning" size={14} />
                            </span>
                            {flow.problem}
                          </span>
                        )}
                        {flow.unsure && !flow.who && !flow.problem && (
                          <span className="small soft">
                            Can’t tell from the file
                          </span>
                        )}
                        {!flow.file && workflows.items && (
                          <span className="small soft">
                            Not among the files on the default branch
                          </span>
                        )}
                      </td>
                      <td className="num">{jobs.length}</td>
                      <td className="num">
                        {failed ? <b className="failed">{failed}</b> : 0}
                      </td>
                      <td className="num">{typical(jobs.map(length))}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </section>
      </div>
    </main>
  );
}
