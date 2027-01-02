import { LineCounter, parseDocument, isMap } from "yaml";

type Row = Record<string, unknown>;
export type Job = {
  file: string;
  workflow?: string;
  line: number;
  name: string;
  labels: string[];
  group?: string;
  reason?: string;
  variant?: string;
};
export type Analysis = { jobs: Job[]; warnings: string[]; count: number };

function object(value: unknown): Row {
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw Error("Expected a mapping");
  return value as Row;
}

function list(value: unknown): unknown[] {
  if (!Array.isArray(value) || value.length > 256)
    throw Error("Unsupported matrix");
  return value;
}

// Includes may overwrite earlier additions, but never an original axis.
function expand(value: unknown): Row[] {
  if (value === undefined) return [{}];
  const matrix = object(value);
  const axes = Object.keys(matrix).filter(
    (k) => k !== "include" && k !== "exclude",
  );
  let rows: Row[] = axes.length ? [{}] : [];
  for (const key of axes) {
    const values = list(matrix[key]);
    if (!values.length || rows.length * values.length > 256)
      throw Error("Matrix limit");
    rows = rows.flatMap((row) => values.map((v) => ({ ...row, [key]: v })));
  }
  for (const exclude of list(matrix.exclude ?? []).map(object)) {
    const entries = Object.entries(exclude);
    if (
      entries.some(
        ([k, v]) =>
          !axes.includes(k) ||
          typeof v === "object" ||
          String(v).includes("${{"),
      )
    )
      throw Error("Dynamic exclusion");
    rows = rows.filter((row) => !entries.every(([k, v]) => row[k] === v));
  }
  const result = rows.map((row) => ({ ...row }));
  for (const include of list(matrix.include ?? []).map(object)) {
    let matched = false;
    rows.forEach((row, i) => {
      if (
        axes.every((k) => !Object.hasOwn(include, k) || include[k] === row[k])
      ) {
        result[i] = { ...result[i], ...include };
        matched = true;
      }
    });
    if (!matched) result.push(include);
  }
  if (!result.length || result.length > 256)
    throw Error("Empty or large matrix");
  return result;
}

function resolve(value: unknown, row: Row): string {
  if (typeof value !== "string") throw Error("Unsupported selector");
  if (value.length > 1024) throw Error("Selector too long");
  const label = value.replace(
    /\$\{\{\s*matrix\.([\w.-]+)\s*\}\}/gi,
    (_, key: string) => {
      const part = key
        .split(".")
        .reduce<unknown>(
          (v, k) => (Object.hasOwn(object(v), k) ? object(v)[k] : undefined),
          row,
        );
      if (typeof part !== "string" && typeof part !== "number")
        throw Error("Dynamic");
      if (String(part).length > 256) throw Error("Matrix label too long");
      return String(part);
    },
  );
  if (!label.trim() || label.includes("${{") || label.length > 256)
    throw Error("Dynamic");
  return label;
}

function resolveLabels(values: unknown[], row: Row) {
  const result: string[] = [];
  for (const v of values) {
    const key =
      typeof v === "string" &&
      v.match(/^\s*\$\{\{\s*matrix\.([\w.-]+)\s*\}\}\s*$/i)?.[1];
    const item = key
      ? key
          .split(".")
          .reduce<unknown>(
            (part, k) =>
              Object.hasOwn(object(part), k) ? object(part)[k] : undefined,
            row,
          )
      : undefined;
    if (Array.isArray(item)) {
      if (item.length + result.length > 64 || !item.length)
        throw Error("Unsupported labels");
      for (const label of item) result.push(resolve(label, {}));
    } else result.push(resolve(v, row));
  }
  if (result.length > 64) throw Error("Unsupported labels");
  return result;
}

export function analyze(files: Record<string, string>): Analysis {
  const jobs: Job[] = [],
    warnings: string[] = [];
  let count = 0;
  for (const [file, text] of Object.entries(files)) {
    try {
      const lineCounter = new LineCounter();
      const doc = parseDocument(text, { lineCounter, prettyErrors: false });
      if (doc.errors.length || doc.warnings.length)
        throw Error("Invalid or unsupported YAML");
      const mapping = doc.get("jobs");
      if (!isMap(mapping)) throw Error("Missing jobs");
      const entries = object(doc.toJS({ maxAliasCount: 100 }).jobs);
      count++;
      for (const [name, raw] of Object.entries(entries)) {
        const node = mapping.get(name, true);
        const line = isMap(node)
          ? lineCounter.linePos(node.range?.[0] ?? 0).line
          : 1;
        const workflow = doc.get("name");
        const base = {
          file,
          name,
          line,
          labels: [],
          workflow: typeof workflow === "string" ? workflow : undefined,
        };
        if (jobs.length >= 1024)
          return {
            jobs,
            count,
            warnings: [...warnings, "Stopped at 1,024 variants"],
          };
        try {
          const job = object(raw);
          if (job.uses) {
            jobs.push({ ...base, reason: "Reusable workflow" });
            continue;
          }
          const selector = job["runs-on"];
          const spec =
            typeof selector === "string" || Array.isArray(selector)
              ? { labels: selector }
              : object(selector);
          if (Object.keys(spec).some((k) => !["labels", "group"].includes(k)))
            throw Error();
          const rows = expand(
            job.strategy === undefined
              ? undefined
              : object(job.strategy).matrix,
          );
          if (jobs.length + rows.length > 1024) throw Error();
          for (const row of rows) {
            const variant =
              rows.length > 1 ? JSON.stringify(row).slice(0, 240) : undefined;
            try {
              const group =
                spec.group === undefined ? undefined : resolve(spec.group, row);
              const values = Array.isArray(spec.labels)
                ? spec.labels
                : spec.labels === undefined
                  ? []
                  : [spec.labels];
              if ((!group && !values.length) || values.length > 64)
                throw Error();
              jobs.push({
                ...base,
                group,
                variant,
                labels: resolveLabels(values, row),
              });
            } catch {
              jobs.push({
                ...base,
                variant,
                reason: "Dynamic or unsupported target",
              });
            }
          }
        } catch {
          jobs.push({ ...base, reason: "Unresolved job or matrix" });
        }
      }
    } catch {
      warnings.push(file + " could not be parsed safely");
    }
  }
  return { jobs, warnings, count };
}
