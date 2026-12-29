import React, { useId } from "react";
import { Icon, cx, type IconName } from "./buttons";
export function Segmented<T extends string>({
  label,
  options,
  value,
  disabled,
  onChange,
}: {
  label: string;
  options: { value: T; label: string }[];
  value: T;
  disabled?: boolean;
  onChange: (value: T) => void;
}) {
  return (
    <div className="rd-seg" role="group" aria-label={label}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className={cx("rd-seg-opt", option.value === value && "rd-seg-on")}
          aria-pressed={option.value === value}
          disabled={disabled}
          onClick={() => option.value !== value && onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function Switch({
  label,
  hint,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  hint: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  const id = useId();
  return (
    <div className="rd-switch">
      <span className="rd-switch-text">
        <span id={id} className="rd-switch-label">
          {label}
        </span>
        <span id={`${id}n`} className="rd-switch-hint">
          {hint}
        </span>
      </span>
      <button
        type="button"
        role="switch"
        className="rd-switch-track"
        aria-checked={checked}
        aria-labelledby={id}
        aria-describedby={`${id}n`}
        disabled={disabled}
        onClick={() => onChange(!checked)}
      >
        <span className="rd-switch-thumb">
          {checked && <Icon name="check" size={12} />}
        </span>
      </button>
    </div>
  );
}

export function TextField({
  label,
  hideLabel,
  hint,
  error,
  icon,
  iconAfter,
  mono,
  value,
  onChange,
  ...rest
}: {
  label: string;
  hideLabel?: boolean;
  hint?: string;
  error?: string;
  icon?: IconName;
  iconAfter?: IconName;
  mono?: boolean;
  value: string;
  onChange: (value: string) => void;
} & Omit<React.InputHTMLAttributes<HTMLInputElement>, "onChange" | "value">) {
  const id = useId();
  const note = error || hint;
  return (
    <div className={cx("rd-field", !!error && "rd-field-bad")}>
      <label
        htmlFor={id}
        className={cx("rd-field-label", hideLabel && "rd-sr")}
      >
        {label}
      </label>
      <span className="rd-field-box">
        {icon && <Icon name={icon} />}
        <input
          id={id}
          type="text"
          autoComplete="off"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          {...rest}
          className={mono ? "rd-mono" : undefined}
          value={value}
          aria-invalid={!!error || undefined}
          aria-describedby={note ? `${id}n` : undefined}
          onChange={(e) => onChange(e.target.value)}
        />
        {iconAfter && <Icon name={iconAfter} />}
      </span>
      {note && (
        <span id={`${id}n`} className="rd-field-note">
          {error && <Icon name="warning" size={14} />}
          <span>{note}</span>
        </span>
      )}
    </div>
  );
}

export function Chip({
  children,
  disabled,
  onRemove,
}: {
  children: string;
  disabled?: boolean;
  onRemove?: () => void;
}) {
  return (
    <span className={cx("rd-chip", !onRemove && "rd-chip-fixed")}>
      <span className="rd-chip-text">{children}</span>
      {onRemove && (
        <button
          type="button"
          className="rd-chip-x"
          aria-label={`Remove label ${children}`}
          disabled={disabled}
          onClick={onRemove}
        >
          <Icon name="close" size={12} />
        </button>
      )}
    </span>
  );
}
