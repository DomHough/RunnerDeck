import { ChartPair } from "./ChartInspector";
import { useEffect, useState } from "react";
import { useVisible } from "./visibility";
import { invoke } from "@tauri-apps/api/core";
import { UsageChart, type Reading } from "./UsageChart";

export type Trace = { started: number; pid: number };
export const ranges = [2, 10, 30, 60];
export const percent = (n: number) => Math.round(n) + "%";
const mib = 2 ** 20;
export const gib = (bytes: number) => (bytes / 2 ** 30).toFixed(1) + " GiB";
export const ram = (bytes: number) =>
  bytes >= 1024 * mib ? gib(bytes) : Math.ceil(bytes / mib) + " MiB";

export function TimeRange({
  minutes,
  select,
  job = false,
}: {
  minutes: number;
  select: (n: number) => void;
  job?: boolean;
}) {
  return (
    <div
      className="time-range"
      role="group"
      aria-label={job ? "Job timeframe" : "Chart timeframe"}
    >
      {(job ? [0, ...ranges] : ranges).map((n) => (
        <button
          type="button"
          key={n}
          aria-pressed={n === minutes}
          onClick={() => select(n)}
        >
          {n === 0 ? "Full job" : n === 60 ? "1 hr" : n + " min"}
        </button>
      ))}
    </div>
  );
}

export function JobCharts({
  trace,
  recent,
  minutes = 0,
  until,
  live = false,
}: {
  trace: Trace;
  recent?: Reading[];
  minutes?: number;
  until: number;
  live?: boolean;
}) {
  const [override, setOverride] = useState<number>();
  const [recording, setRecording] = useState<Reading[]>();
  const [error, setError] = useState("");
  const [position, setPosition] = useState<number>();
  const { pid, started } = trace;
  const range = override ?? minutes;
  const archive = !recent || override !== undefined;
  const visible = useVisible();
  useEffect(() => {
    if (!archive || !visible) return;
    let closed = false;
    setError("");
    invoke<Reading[]>("worker_usage", { pid, started })
      .then((rows) => {
        if (!closed) setRecording(rows);
      })
      .catch((e) => {
        if (!closed) setError(String(e));
      });
    return () => {
      closed = true;
    };
  }, [archive, pid, started, visible]);
  // Preserve the tail as it rolls out of the live window while the chart stays open.
  useEffect(() => {
    if (!archive || !recent) return;
    setRecording((prev) => {
      if (!prev) return prev;
      const tail = prev.at(-1)?.at ?? -1;
      const newer = recent.filter((p) => p.at > tail);
      return newer.length ? [...prev, ...newer] : prev;
    });
  }, [archive, recent]);
  // Live updates overlap the saved tail. Prefer fresh samples without duplicating them.
  const first = recent?.[0]?.at ?? Infinity;
  const all = archive
    ? [...(recording ?? []).filter((p) => p.at < first), ...(recent ?? [])]
    : (recent ?? []);
  const origin = Math.min(started * 1000, all[0]?.at ?? Infinity);
  const timeline = archive;
  const end = timeline
    ? Math.max(origin + 1, all.at(-1)?.at ?? 0, live || !recent ? until : 0)
    : until;
  const span = range === 0 ? end - origin : range * 60000;
  const right = position === undefined ? end : Math.min(position, end);
  const from = timeline ? Math.max(origin, right - span) : right - span;
  const points = all.filter((p) => p.at >= from && p.at <= right);
  const cpuMax = Math.max(
    100,
    Math.ceil(points.reduce((peak, p) => Math.max(peak, p.cpu), 0) / 100) * 100,
  );
  const memoryMax =
    Math.max(
      64,
      2 **
        Math.ceil(
          Math.log2(
            points.reduce((peak, p) => Math.max(peak, p.memory), 0) / mib,
          ),
        ),
    ) * mib;
  const props = {
    points,
    end: right,
    minutes: range,
    from,
    origin: timeline ? origin : undefined,
    finished: !live || right < end,
  };
  const partial =
    archive &&
    recording &&
    all.length > 0 &&
    ((all[0]?.at ?? 0) - origin > 7500 ||
      end - (all.at(-1)?.at ?? end) > 7500 ||
      all.some((p, i) => i > 0 && p.at - (all[i - 1]?.at ?? 0) > 7500));
  return (
    <div className="job-charts">
      <div className="perf-line">
        <small>
          PID {pid} · {timeline ? "Elapsed job time" : "Live usage"}
        </small>
        <TimeRange
          job
          minutes={range}
          select={(n) => {
            setOverride(n);
            setPosition(undefined);
          }}
        />
      </div>
      {timeline && end - origin > span && (
        <input
          aria-label="Browse job timeline"
          type="range"
          min={origin + span}
          max={end}
          value={right}
          onChange={(e) => setPosition(Number(e.target.value))}
        />
      )}
      {archive && error && (
        <small role="alert">Could not load recording. {error}</small>
      )}
      {partial && (
        <small>
          Partial recording · Gaps show when no samples were collected.
        </small>
      )}
      {points.length ? (
        <ChartPair points={points} end={right} span={right - from}>
          <UsageChart
            {...props}
            metric="cpu"
            maximum={cpuMax}
            format={percent}
          />
          <UsageChart
            {...props}
            metric="memory"
            maximum={memoryMax}
            format={ram}
          />
        </ChartPair>
      ) : (
        <p>
          {archive && !recording && !error
            ? "Loading recording…"
            : "No samples in this interval."}
        </p>
      )}
    </div>
  );
}
