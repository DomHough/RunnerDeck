import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import {
  copyText,
  invoke,
  message,
  type LogCursor,
  type LogChunk,
  type Runner,
} from "./api";
import { Icon } from "./ui";
import type { Theme } from "./theme";

const FONT = '"Spline Sans Mono Variable"';
const colours = () => {
  const style = getComputedStyle(document.documentElement);
  const token = (name: string) => style.getPropertyValue(name).trim();
  return {
    background: token("--console"),
    foreground: token("--console-ink"),
    cursor: token("--console-live"),
    selectionBackground: token("--console-line"),
    brightBlack: token("--console-soft"),
    green: token("--console-live"),
    red: token("--console-fail"),
  };
};
/** Quiet timestamps, and a result you can find while scrolling. */
const paint = (text: string) =>
  text
    .replace(/^\[?\d{4}-\d\d-\d\d \d\d:\d\d:\d\dZ:?/gm, "\x1b[90m$&\x1b[39m")
    .replace(
      /( with result: )(\w+)/g,
      (_, before: string, result: string) =>
        `${before}\x1b[${/^Succeeded/.test(result) ? "32" : /^(Failed|Abandoned)$/.test(result) ? "31" : "39"}m${result}\x1b[39m`,
    );

// Reuse only the last measured geometry. No terminal, runner data or DOM
// references survive disposal.
let lastFit:
  { width: number; height: number; cols: number; rows: number } | undefined;

export function Console({ runner, theme }: { runner: Runner; theme: Theme }) {
  const [archive, setArchive] = useState(0);
  const [end, setEnd] = useState(false);
  const [importing, setImporting] = useState(false);
  const refreshEvents = async () => {
    setImporting(true);
    try {
      await invoke("import_service_events", {
        id: runner.id,
        identity: runner.identity,
      });
      setArchive(0);
    } catch (e) {
      terminal.current?.writeln(message(e));
    } finally {
      setImporting(false);
    }
  };
  const screen = useRef<HTMLDivElement>(null);
  const terminal = useRef<Terminal>();
  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    let cleanup = () => {};
    const open = async () => {
      // The terminal measures its font once, so the font has to be there first.
      await document.fonts.load(`450 13px ${FONT}`).catch(() => {});
      if (cancelled || !screen.current) return;
      const host = screen.current;
      const size =
        lastFit &&
        lastFit.width === host.clientWidth &&
        lastFit.height === host.clientHeight
          ? lastFit
          : undefined;
      const term = new Terminal({
        cols: size?.cols ?? 80,
        rows: size?.rows ?? 24,
        disableStdin: true,
        convertEol: true,
        scrollback: 2000,
        fontFamily: `${FONT}, ui-monospace, "SF Mono", Menlo, Consolas, monospace`,
        fontSize: 13,
        fontWeight: 450,
        fontWeightBold: 600,
        lineHeight: 1.35,
        cursorInactiveStyle: "none",
        theme: colours(),
      });
      const fit = new FitAddon();
      term.loadAddon(fit);
      const measure = () => {
        fit.fit();
        lastFit = {
          width: host.clientWidth,
          height: host.clientHeight,
          cols: term.cols,
          rows: term.rows,
        };
      };
      const resize = new ResizeObserver(measure);
      const attach = () => {
        if (term.element) return;
        term.open(host);
        measure();
        resize.observe(host);
        terminal.current = term;
      };
      const write = (data: string) =>
        new Promise<void>((done) => term.write(data, done));
      cleanup = () => {
        resize.disconnect();
        term.dispose();
        terminal.current = undefined;
      };
      const cursors = new Map<string, LogCursor>();
      let failed = "";
      const poll = async () => {
        let active = false;
        try {
          const chunks = await invoke<LogChunk[]>("logs", {
            id: runner.id,
            identity: runner.identity,
            offsets: Object.fromEntries(cursors),
            archive,
          });
          if (cancelled) return;
          failed = "";
          setEnd(archive > 0 && !chunks.length);
          // When the geometry is known, parse the initial backlog before
          // mounting the viewport. Otherwise xterm updates its scrollbar once
          // per line. Leave a line feed for the attached viewport to sync.
          let initial = chunks[0]?.data ?? "";
          if (!term.element && size && !archive && initial.length >= 4096) {
            const split = initial.lastIndexOf("\n");
            if (split > 0 && !initial.includes("\x1b")) {
              await write(paint(initial.slice(0, split)));
              if (cancelled) return;
              initial = initial.slice(split);
            }
          }
          attach();
          if (archive && !chunks.length) term.writeln("No older sources.");
          for (const chunk of chunks) {
            if (cancelled) return;
            cursors.delete(chunk.source);
            cursors.set(chunk.source, chunk.cursor);
            if (cursors.size > 32) cursors.delete(cursors.keys().next().value!);
            const data = chunk === chunks[0] ? initial : chunk.data;
            if (!data) continue;
            active = true;
            if (archive) term.writeln(chunk.source);
            await write(paint(data));
          }
        } catch (error) {
          if (!cancelled && failed !== message(error)) {
            attach();
            failed = message(error);
            term.writeln("\r\nRunnerDeck " + failed);
          }
        }
        if (!cancelled && !archive)
          timer = setTimeout(poll, active ? 750 : 3000);
      };
      void poll();
    };
    void open();
    return () => {
      cancelled = true;
      clearTimeout(timer);
      cleanup();
    };
  }, [runner.id, runner.identity, archive]);
  useEffect(() => {
    if (terminal.current) terminal.current.options.theme = colours();
  }, [theme]);
  const copy = () => {
    const term = terminal.current;
    if (!term) return;
    const selected = term.getSelection();
    if (!selected) term.selectAll();
    void copyText((selected || term.getSelection()).trimEnd());
    if (!selected) term.clearSelection();
  };
  return (
    <section className="rd-console" aria-label="Runner output">
      <header className="rd-console-bar">
        <Icon name="prompt" />
        <span className="rd-console-title">Output</span>
        <span className="rd-console-src">
          {runner.service ? "Service log" : "Foreground log"}
        </span>
        <span className="rd-console-gap" />
        {runner.service && /Windows/i.test(navigator.userAgent) && (
          <button
            className="rd-console-act"
            type="button"
            disabled={importing}
            onClick={refreshEvents}
          >
            Import events
          </button>
        )}
        {!!archive && (
          <button
            className="rd-console-act"
            type="button"
            onClick={() => setArchive(0)}
          >
            Back to live
          </button>
        )}
        <button
          className="rd-console-act"
          type="button"
          disabled={!!archive && end}
          onClick={() => setArchive((n) => n + 1)}
        >
          Older sources
        </button>
        <button type="button" className="rd-console-act" onClick={copy}>
          <Icon name="copy" />
          Copy
        </button>
        <button
          type="button"
          className="rd-console-act"
          onClick={() => terminal.current?.clear()}
        >
          <Icon name="clear" />
          Clear display
        </button>
      </header>
      <div className="rd-console-screen" ref={screen} />
    </section>
  );
}
