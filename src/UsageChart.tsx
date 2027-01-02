import { useMemo } from "react";
import { useInspector } from "./ChartInspector";
export type Reading = {
  at: number;
  cpu: number;
  memory: number;
  step?: string | null;
  workers?: { pid: number; id: string | null; step?: string | null }[];
};
function offset(ms: number) {
  const seconds = Math.floor(ms / 1000);
  return [
    Math.floor(seconds / 3600),
    Math.floor(seconds / 60) % 60,
    seconds % 60,
  ]
    .map((n) => String(n).padStart(2, "0"))
    .join(":");
}

export function UsageChart({
  points,
  metric,
  maximum,
  format,
  end,
  minutes = 2,
  from,
  origin,
  finished = false,
}: {
  points: Reading[];
  end?: number;
  minutes?: number;
  from?: number;
  origin?: number;
  finished?: boolean;
  metric: "cpu" | "memory";
  maximum: number;
  format: (n: number) => string;
}) {
  const last = points[points.length - 1];
  const now = end ?? last?.at ?? 0;
  const windowMs =
    from === undefined ? minutes * 60_000 : Math.max(1, now - from);
  const { handlers, selected } = useInspector(points, now, windowMs);
  // Moving the cursor should not rebuild thousands of SVG coordinates.
  const { xFor, yFor, peak, lines } = useMemo(() => {
    const xFor = (at: number) => 400 * (1 - (now - at) / windowMs);

    const peak = points.reduce((high, p) => Math.max(high, p[metric]), 0);
    const yFor = (value: number) =>
      80 * (1 - Math.min(1, value / (maximum || 1)));
    const segments: string[][] = [];
    let segment: string[] = [];
    let previous: Reading | undefined;
    for (const point of points) {
      // Leave a gap when polling paused or failed.
      if (!previous || point.at - previous.at > 7500) {
        segment = [];
        segments.push(segment);
      }
      previous = point;
      const x = xFor(point.at);
      const y = yFor(point[metric]);
      segment.push(`${x},${y}`);
    }

    const lines = segments.map((s) =>
      s.length === 1 ? s[0] + " " + s[0] : s.join(" "),
    );
    return { xFor, yFor, peak, lines };
  }, [points, now, metric, maximum, windowMs]);
  if (!last) return null;
  const ended = finished || last.at < now;
  const range =
    origin === undefined
      ? "the last " + minutes + " minutes"
      : "job time " +
        offset(now - windowMs - origin) +
        " – " +
        offset(now - origin);
  const label = metric === "cpu" ? "CPU" : "Memory";
  return (
    <figure className={`usage-chart ${metric}`}>
      <figcaption>
        <span>
          {label} · {ended && "Last "}
          <b>{format(last[metric])}</b>
        </span>
        <small>Peak {format(peak)}</small>
      </figcaption>
      <div className="usage-plot">
        <small>{format(maximum)}</small>
        {!ended && points.length === 1 && <span>Collecting samples…</span>}
        <svg
          {...handlers}
          viewBox="0 0 400 80"
          preserveAspectRatio="none"
          role="img"
          aria-label={`${label} over ${range}, ${points.length} samples`}
        >
          <path d="M0 0H400 M0 40H400 M0 80H400" stroke="var(--line)" />
          {lines.map((line, i) => (
            <polyline
              key={i}
              points={line}
              stroke="currentColor"
              fill="none"
              strokeWidth="2.5"
              strokeLinecap="round"
              strokeLinejoin="round"
              vectorEffect="non-scaling-stroke"
            />
          ))}
          <circle
            cx={xFor(last.at)}
            cy={yFor(last[metric])}
            r="3"
            fill="currentColor"
          />
          {selected && (
            <line
              x1={xFor(selected.at)}
              x2={xFor(selected.at)}
              y1={0}
              y2={80}
              stroke="var(--ink)"
              strokeDasharray="3 3"
              vectorEffect="non-scaling-stroke"
            />
          )}
        </svg>
        {selected && (
          <i
            aria-hidden="true"
            className="sample-marker"
            style={{
              left: xFor(selected.at) / 4 + "%",
              top: yFor(selected[metric]) * 1.25 + "%",
            }}
          />
        )}
        <small>0</small>
      </div>
      <div className="usage-axis">
        {origin === undefined ? (
          <>
            <span>{minutes} min ago</span>
            <span>{minutes / 2} min ago</span>
            <span>Now</span>
          </>
        ) : (
          [0, 0.5, 1].map((step) => (
            <span key={step}>
              {offset(now - origin - (1 - step) * windowMs)}
            </span>
          ))
        )}
      </div>
    </figure>
  );
}
