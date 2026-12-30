import { useVisible } from "./visibility";
import { useEffect, useState, useRef } from "react";
import {
  invoke,
  message,
  type Runner,
  type Job,
  type Step,
  type JobLink,
  type Finished,
} from "./api";
/** The runner's current job, or its last one, as GitHub reports it. */
export function useJob(runner: Runner, wanted: boolean) {
  const running = !!runner.current_job;
  const last = runner.recent[runner.recent.length - 1] as Finished | undefined;
  // A job keeps its start time when it finishes, so it is followed to the end.
  const key = running
    ? (runner.current_started ?? "")
    : last
      ? (last.started ?? last.at)
      : "";
  const linked = running || !!last?.link;
  const [found, setFound] = useState<{ key: string; job: Job }>();
  const [failure, setFailure] = useState({ key: "", error: "" });
  const [attempt, setAttempt] = useState(0);
  const isRunning = useRef(running);
  isRunning.current = running;
  const visible = useVisible();
  useEffect(() => {
    if (!visible) return;
    if (!wanted || !key || !linked) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    let misses = 0;
    const look = async () => {
      let wait = 4000;
      try {
        const job = await invoke<Job | null>("runner_job", {
          id: runner.id,
          running: isRunning.current,
        });
        if (!live) return;
        setFailure({ key: "", error: "" });
        if (job) {
          setFound({ key, job });
          if (job.status === "completed") return;
        } else wait = Math.min(20_000, 3000 * ++misses);
      } catch (e) {
        if (!live) return;
        setFailure({ key, error: message(e) });
        wait = 20_000;
      }
      timer = setTimeout(look, wait);
    };
    void look();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [visible, runner.id, key, linked, wanted, attempt]);
  return {
    job: found && found.key === key ? found.job : undefined,
    error: failure.key === key ? failure.error : "",
    retry: () => {
      setFailure({ key: "", error: "" });
      setAttempt((old) => old + 1);
    },
  };
}

export const linkOf = (job: Job): JobLink => ({
  url: job.html_url,
  workflow: job.workflow_name ?? "",
  branch: job.head_branch ?? "",
  queued: job.created_at,
});

/** The output of one step: nearly live while the job runs, from GitHub once it has ended. */
export function useOutput(runner: string, job: Job, step: Step | undefined) {
  const ended = job.status === "completed";
  const { url, workflow, branch, queued } = linkOf(job);
  const from = step?.started_at ?? "";
  const to = step?.completed_at ?? null;
  const key = step ? JSON.stringify([runner, url, step.number, from]) : "";
  const [output, setOutput] = useState({ key: "", text: "", final: "" });
  const final = ended ? (to ?? "completed") : "";
  const complete = output.key === key && ended && output.final === final;
  const [failed, setFailed] = useState(false);
  const visible = useVisible();
  useEffect(() => {
    if (!visible || !key || !from || complete) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    let tries = 0;
    setFailed(false);
    const read = async () => {
      let text = "";
      try {
        text = await invoke<string>("step_output", {
          id: runner,
          from,
          to,
          link: ended ? { url, workflow, branch, queued } : null,
        });
      } catch {
        // GitHub can take a moment to have the log of a job that just ended.
      }
      if (!live) return;
      if (text) {
        setOutput((old) =>
          old.key === key && old.text === text && old.final === final
            ? old
            : { key, text, final },
        );
      }
      if (!ended) timer = setTimeout(read, 1500);
      else if (!text && ++tries < 6) timer = setTimeout(read, 5000);
      else if (!text) setFailed(true);
    };
    void read();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [
    visible,
    runner,
    key,
    from,
    to,
    ended,
    complete,
    final,
    url,
    workflow,
    branch,
    queued,
  ]);
  return { text: output.key === key ? output.text : "", failed };
}
