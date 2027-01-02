import React, { useState, useRef, useEffect } from "react";
import { copyText } from "../api";
export const cx = (...names: (string | false | undefined)[]) =>
  names.filter(Boolean).join(" ");

// 16px grid, 1.5 stroke, square caps and mitred joins: the geometry of the >_ mark.
const PATHS = {
  pause: ["M5.5 3v10", "M10.5 3v10"],
  play: ["M5 3.5v9l7-4.5z"],
  stop: ["M4 4h8v8H4z"],
  plus: ["M8 3.5v9", "M3.5 8h9"],
  minus: ["M3.5 8h9"],
  search: ["M7 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8z", "M10.2 10.2 13 13"],
  settings: [
    "M2.5 5h5",
    "M11.5 5h2",
    "M9.5 3v4",
    "M2.5 11h2",
    "M8.5 11h5",
    "M6.5 9v4",
  ],
  copy: ["M6 6h7v7H6z", "M10 3H3v7"],
  check: ["M3.5 8.5l3 3 6-7"],
  close: ["M4 4l8 8", "M12 4l-8 8"],
  down: ["M4 6.5l4 4 4-4"],
  right: ["M6.5 4l4 4-4 4"],
  external: ["M9 3h4v4", "M13 3 7.5 8.5", "M11 9.5V13H3V5h3.5"],
  warning: ["M8 2.8 14 13H2z", "M8 6.8v2.4", "M8 11.2v.1"],
  clear: ["M3 4h10", "M3 8h6", "M3 12h4", "M10.5 9.5l3 3", "M13.5 9.5l-3 3"],
  prompt: ["M3 4l4 4-4 4", "M8.5 12H13"],
  list: ["M3 4h10", "M3 8h10", "M3 12h6"],
  question: ["M5.5 6a2.5 2.5 0 1 1 3.6 2.2c-.7.4-1.1.8-1.1 1.6", "M8 12.4v.1"],
};
export type IconName = keyof typeof PATHS;
export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      className="rd-icon"
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="square"
      aria-hidden
    >
      {PATHS[name].map((d) => (
        <path
          key={d}
          d={d}
          fill={name === "play" || name === "stop" ? "currentColor" : "none"}
        />
      ))}
    </svg>
  );
}

type ButtonProps = {
  variant?: "primary" | "secondary" | "quiet" | "danger" | "danger-solid";
  small?: boolean;
  block?: boolean;
  busy?: boolean;
  icon?: IconName;
  /** Shows only the icon. The label becomes its name and tooltip. */
  iconOnly?: string;
} & React.ButtonHTMLAttributes<HTMLButtonElement>;
export function Button({
  variant = "secondary",
  small,
  block,
  busy,
  icon,
  iconOnly,
  children,
  ...rest
}: ButtonProps) {
  return (
    <button
      type="button"
      aria-label={iconOnly}
      title={iconOnly}
      {...rest}
      className={cx(
        "rd-btn",
        rest.className,
        `rd-btn-${variant}`,
        !!iconOnly && "rd-btn-only",
        small && "rd-btn-small",
        block && "rd-btn-block",
      )}
      disabled={rest.disabled || busy}
      aria-busy={busy || undefined}
    >
      {busy ? (
        <span className="rd-spin" aria-hidden />
      ) : (
        icon && <Icon name={icon} />
      )}
      {!iconOnly && <span>{children}</span>}
    </button>
  );
}

export function CopyButton({
  text,
  children,
  ...rest
}: { text: string } & ButtonProps) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>();
  useEffect(() => () => clearTimeout(timer.current), []);
  return (
    <Button
      variant="quiet"
      icon={copied ? "check" : "copy"}
      onClick={() => {
        void copyText(text);
        setCopied(true);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => setCopied(false), 1500);
      }}
      {...rest}
    >
      {copied ? "Copied" : children}
    </Button>
  );
}
