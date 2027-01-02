import {
  createContext,
  useContext,
  useState,
  useLayoutEffect,
  useRef,
  useId,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import type { Reading } from "./UsageChart";

type Cursor = { x: number; y: number; at: number; fraction?: number };
type Inspection = {
  selected?: Reading;
  move: (cursor?: Cursor) => void;
  hint: string;
};
const Inspector = createContext<Inspection | undefined>(undefined);
const clock = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  fractionalSecondDigits: 3,
});

function nearest(points: Reading[], at: number) {
  let lo = 0,
    hi = points.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (points[mid]!.at < at) lo = mid + 1;
    else hi = mid;
  }
  const a = points[lo - 1],
    b = points[lo];
  const result = a && (!b || at - a.at <= b.at - at) ? a : b;
  return result && Math.abs(result.at - at) <= 3750 ? result : undefined;
}

function Tooltip({ cursor, point }: { cursor: Cursor; point?: Reading }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const x =
      cursor.x + width + 24 < innerWidth
        ? cursor.x + 16
        : cursor.x - width - 16;
    el.style.left = Math.max(8, x) + "px";
    el.style.top =
      Math.max(8, Math.min(innerHeight - height - 8, cursor.y - height / 2)) +
      "px";
  }, [cursor, point]);
  return createPortal(
    <div className="usage-tooltip" ref={ref} role="tooltip" aria-live="polite">
      {point ? (
        <>
          <time>{clock.format(point.at)}</time>
          <div className="usage-values">
            <span>
              CPU <b>{point.cpu.toFixed(2)}%</b>
            </span>
            <span>
              RAM <b>{(point.memory / 2 ** 20).toFixed(2)} MiB</b>
            </span>
          </div>
          <div className="usage-bytes">
            {point.memory.toLocaleString()} bytes
          </div>
          {point.workers ? (
            point.workers.length ? (
              point.workers.map((worker) => (
                <div className="usage-step" key={worker.pid}>
                  <span>
                    {worker.id ?? "Unmapped worker"} · PID {worker.pid}
                  </span>
                  {worker.step ?? "Step unavailable"}
                </div>
              ))
            ) : (
              <div className="usage-step">No active workers</div>
            )
          ) : (
            <div className="usage-step">
              <span>Job step</span>
              {point.step ?? "Step unavailable"}
            </div>
          )}
        </>
      ) : (
        <>No sample at this time</>
      )}
    </div>,
    document.body,
  );
}

export function ChartPair({
  points,
  children,
  end,
  span,
}: {
  end: number;
  span: number;
  points: Reading[];
  children: ReactNode;
}) {
  const [cursor, move] = useState<Cursor>();
  const hint = useId();
  const selected =
    cursor &&
    nearest(
      points,
      cursor.fraction === undefined
        ? cursor.at
        : end - span * (1 - cursor.fraction),
    );
  return (
    <Inspector.Provider value={{ selected, move, hint }}>
      <div className="perf-cards">
        {children}
        <span className="rd-sr" id={hint}>
          Use the left and right arrow keys to inspect samples. Press Escape to
          dismiss.
        </span>
        {cursor && <Tooltip cursor={cursor} point={selected} />}
      </div>
    </Inspector.Provider>
  );
}

export function useInspector(points: Reading[], end: number, span: number) {
  const inspection = useContext(Inspector);
  const selected = inspection?.selected;
  if (!inspection) return {};
  const { move, hint } = inspection;
  function show(svg: SVGSVGElement, at: number) {
    const rect = svg.getBoundingClientRect();
    move({
      at,
      x: rect.left + rect.width * (1 - (end - at) / span),
      y: rect.top + rect.height / 2,
    });
  }
  const handlers: React.SVGProps<SVGSVGElement> = {
    tabIndex: 0,
    "aria-describedby": hint,
    onPointerMove: (e) => {
      const rect = e.currentTarget.getBoundingClientRect();
      if (!rect.width) return;
      const fraction = Math.min(
        1,
        Math.max(0, (e.clientX - rect.left) / rect.width),
      );
      move({
        at: end - (1 - fraction) * span,
        fraction,
        x: e.clientX,
        y: rect.top + rect.height / 2,
      });
    },
    onPointerLeave: () => move(),
    onBlur: () => move(),
    onFocus: (e) => {
      if (points.length && !selected)
        show(e.currentTarget, points[points.length - 1]!.at);
    },
    onKeyDown: (e) => {
      if (e.key === "Escape") {
        move();
        return;
      }
      const last = points.length - 1;
      const index = selected ? points.indexOf(selected) : last;
      const target = (
        {
          ArrowLeft: Math.max(0, index - 1),
          ArrowRight: Math.min(last, index + 1),
          Home: 0,
          End: last,
        } as Record<string, number>
      )[e.key];
      if (target === undefined || !points[target]) return;
      e.preventDefault();
      show(e.currentTarget, points[target].at);
    },
  };
  return { handlers, selected };
}
