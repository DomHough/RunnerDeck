import React, { useId, useEffect, useRef } from "react";
import { Icon, Button } from "./buttons";
export function Banner({
  tone = "warn",
  title,
  children,
  action,
  onAction,
  onDismiss,
}: {
  tone?: "warn" | "fail";
  title: string;
  children?: React.ReactNode;
  action?: string;
  onAction?: () => void;
  onDismiss?: () => void;
}) {
  return (
    <div
      className={`rd-banner rd-banner-${tone}`}
      role={tone === "fail" ? "alert" : "status"}
    >
      <Icon name="warning" />
      <div className="rd-banner-text">
        <strong>{title}</strong>
        {children && <span>{children}</span>}
      </div>
      {action && (
        <Button small onClick={onAction}>
          {action}
        </Button>
      )}
      {onDismiss && (
        <Button
          small
          variant="quiet"
          icon="close"
          iconOnly="Dismiss"
          onClick={onDismiss}
        />
      )}
    </div>
  );
}

/** Only for decisions that can't be undone. */
export function Dialog({
  title,
  children,
  cancel = "Cancel",
  confirm,
  danger = true,
  busy,
  disabled,
  onCancel,
  onConfirm,
}: {
  title: string;
  children: React.ReactNode;
  cancel?: string;
  confirm: string;
  danger?: boolean;
  busy: boolean;
  disabled?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const id = useId();
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className="rd-dialog"
      aria-labelledby={id}
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) onCancel();
      }}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!busy && !disabled) onConfirm();
        }}
      >
        <h2 id={id} className="rd-dialog-title">
          {title}
        </h2>
        <div className="rd-dialog-body">{children}</div>
        <div className="rd-dialog-foot">
          <Button disabled={busy} onClick={onCancel}>
            {cancel}
          </Button>
          <Button
            type="submit"
            variant={danger ? "danger-solid" : "primary"}
            disabled={disabled}
            busy={busy}
          >
            {confirm}
          </Button>
        </div>
      </form>
    </dialog>
  );
}
