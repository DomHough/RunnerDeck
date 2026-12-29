import { useEffect, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { copyText, invoke, message, type LogChunk, type Runner } from "./api";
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
    .replace(
      /^\[?\d{4}-\d\d-\d\d \d\d:\d\d:\d\dZ:?/gm,
      (time) => `\x1b[90m${time}\x1b[39m`,
    )
    .replace(
      /( with result: )(\w+)/g,
      (_, before: string, result: string) =>
        `${before}\x1b[${/^Succeeded/.test(result) ? "32" : /^(Failed|Abandoned)$/.test(result) ? "31" : "39"}m${result}\x1b[39m`,
    );

export function Console({ runner, theme }: { runner: Runner; theme: Theme }) {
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
      const term = new Terminal({
        disableStdin: true,
        convertEol: true,
        scrollback: 10000,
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
      term.open(screen.current);
      fit.fit();
      terminal.current = term;
      const resize = new ResizeObserver(() => fit.fit());
      resize.observe(screen.current);
      cleanup = () => {
        resize.disconnect();
        term.dispose();
        terminal.current = undefined;
      };
      const offsets: Record<string, number> = {};
      const poll = async () => {
        try {
          const chunks = await invoke<LogChunk[]>("logs", {
            id: runner.id,
            offsets,
          });
          if (cancelled) return;
          for (const chunk of chunks) {
            offsets[chunk.source] = chunk.offset;
            if (chunk.data) term.write(paint(chunk.data));
          }
        } catch (error) {
          if (!cancelled) term.writeln(`\r\nRunnerDeck: ${message(error)}`);
        }
        if (!cancelled) timer = setTimeout(poll, 750);
      };
      void poll();
    };
    void open();
    return () => {
      cancelled = true;
      clearTimeout(timer);
      cleanup();
    };
  }, [runner.id]);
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
