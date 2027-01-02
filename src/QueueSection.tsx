import { useEffect, useState } from "react";
import { Button, Icon } from "./ui";

const pageSize = 10;
export function QueueSection<T>({
  title,
  note,
  items,
  children,
  footer,
}: {
  title: string;
  note?: React.ReactNode;
  items: T[];
  children: (item: T) => React.ReactNode;
  footer?: React.ReactNode;
}) {
  const [expanded, setExpanded] = useState(true);
  const [page, setPage] = useState(0);
  const last = Math.max(0, Math.ceil(items.length / pageSize) - 1);
  const current = Math.min(page, last);
  const start = current * pageSize;
  useEffect(() => setPage((old) => Math.min(old, last)), [last]);
  return (
    <section className="queue-part">
      <div className="queue-title">
        <h2 className="heading">
          {items.length ? (
            <button
              type="button"
              className="queue-fold"
              aria-label={`${title} ${items.length}`}
              aria-expanded={expanded}
              onClick={() => setExpanded(!expanded)}
            >
              <Icon name={expanded ? "down" : "right"} />
              <span>{title}</span>
              <span className="small soft">{items.length}</span>
            </button>
          ) : (
            title
          )}
        </h2>
        {note && <span className="small soft">{note}</span>}
        {expanded && last > 0 && (
          <div className="queue-pages row gap-2">
            <Button
              small
              aria-label={`Previous page of ${title}`}
              disabled={!current}
              onClick={() => setPage(current - 1)}
            >
              Previous
            </Button>
            <span className="small soft" role="status">
              {start + 1}–{Math.min(start + pageSize, items.length)} of{" "}
              {items.length}
            </span>
            <Button
              small
              aria-label={`Next page of ${title}`}
              disabled={current === last}
              onClick={() => setPage(current + 1)}
            >
              Next
            </Button>
          </div>
        )}
      </div>
      {expanded && items.length > 0 && (
        <>
          <ul>{items.slice(start, start + pageSize).map(children)}</ul>
          {footer}
        </>
      )}
    </section>
  );
}
