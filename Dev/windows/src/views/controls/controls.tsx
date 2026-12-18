import { type KeyboardEvent, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "./Icon";

/** A problem in words for the user, with a way to dismiss it, and optionally one way forward. */
export function InfoBar({
  text,
  tone = "warning",
  onDismiss,
  action,
}: {
  text: string;
  tone?: "warning" | "error" | "info";
  onDismiss?: () => void;
  action?: { label: string; run: () => void };
}) {
  const icon: IconName = tone === "info" ? "info" : "warning";
  return (
    <div className={`infobar infobar-${tone}`} role={tone === "info" ? "status" : "alert"}>
      <Icon name={icon} className="infobar-icon" />
      <p className="infobar-text selectable">{text}</p>
      {action && (
        <button type="button" className="button small" onClick={action.run}>
          {action.label}
        </button>
      )}
      {onDismiss && (
        <button type="button" className="icon-button small" aria-label="Dismiss" title="Dismiss" onClick={onDismiss}>
          <Icon name="close" />
        </button>
      )}
    </div>
  );
}

/** A failure beside the control that caused it. */
export function InlineError({ text }: { text: string | null }) {
  if (text === null) return null;
  return (
    <p className="inline-error selectable" role="alert">
      {text}
    </p>
  );
}

export function ProgressBar({ value, label }: { value: number; label: string }) {
  const percent = Math.round(Math.min(1, Math.max(0, value)) * 100);
  return (
    <div className="progress" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
      <span style={{ width: `${percent}%` }} />
    </div>
  );
}

export function Spinner({ label }: { label?: string }) {
  return (
    <span className="spinner-line" role={label ? "status" : undefined}>
      <span className="spinner" aria-hidden="true" />
      {label}
    </span>
  );
}

export function Switch({
  checked,
  label,
  onChange,
  disabled,
}: {
  checked: boolean;
  label: string;
  onChange: (on: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      className="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
    >
      <span className="switch-state" aria-hidden="true">
        {checked ? "On" : "Off"}
      </span>
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
    </button>
  );
}

export interface Choice {
  readonly value: string;
  readonly label: string;
}

export function Select({
  value,
  choices,
  disabled,
  label,
  onChange,
}: {
  value: string;
  choices: readonly Choice[];
  disabled?: boolean;
  label: string;
  onChange: (value: string) => void;
}) {
  return (
    <span className="select">
      <select className="field" disabled={disabled} value={value} aria-label={label} onChange={(e) => onChange(e.target.value)}>
        {choices.map((choice) => (
          <option key={choice.value} value={choice.value}>
            {choice.label}
          </option>
        ))}
      </select>
      <Icon name="chevron" className="select-chevron" />
    </span>
  );
}

/**
 * A long file name loses its middle, so its start and its extension stay readable. The whole name
 * is in the tooltip and read out in full.
 */
export function FileName({ name, className }: { name: string; className?: string }) {
  const dot = name.lastIndexOf(".");
  const extension = dot > 0 && name.length - dot <= 8 ? name.length - dot : 0;
  const cut = Math.max(0, name.length - extension - 6);
  return (
    <span className={className ? `file-name ${className}` : "file-name"} title={name}>
      <span className="file-name-head">{name.slice(0, cut)}</span>
      <span className="file-name-tail">{name.slice(cut)}</span>
    </span>
  );
}

/** A modal over the window: Esc or a click outside closes it, and focus returns where it was. */
export function Dialog({
  label,
  className,
  onClose,
  onKeyDown,
  children,
}: {
  label: string;
  className?: string;
  onClose: () => void;
  onKeyDown?: (event: KeyboardEvent<HTMLDialogElement>) => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const close = useRef(onClose);
  useEffect(() => {
    close.current = onClose;
  });
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    const opener = document.activeElement;
    dialog.showModal();
    // React's autoFocus runs before showModal, which then focuses the first control instead.
    dialog.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  }, []);
  return (
    <dialog
      ref={ref}
      className={className ? `dialog ${className}` : "dialog"}
      aria-label={label}
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        close.current();
      }}
      // Chromium closes a modal anyway on a repeated Escape, without a cancelable cancel event.
      onClose={() => close.current()}
      onClick={(e) => {
        if (e.target === e.currentTarget) close.current();
      }}
    >
      {children}
    </dialog>
  );
}

/** Copies through the host, and says so for a moment. */
export function CopyButton({
  copy,
  label,
  compact,
  accent,
  onError,
}: {
  copy: () => Promise<unknown>;
  label: string;
  compact?: boolean;
  accent?: boolean;
  onError: (error: unknown) => void;
}) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  const run = () => {
    copy().then(() => setCopied(true), onError);
  };
  if (compact) {
    return (
      <button type="button" className="icon-button small" aria-label={label} title={copied ? "Copied" : label} onClick={run}>
        <Icon name={copied ? "check" : "copy"} />
      </button>
    );
  }
  return (
    <button type="button" className={accent ? "button accent" : "button small"} onClick={run}>
      <Icon name={copied ? "check" : "copy"} />
      {copied ? "Copied" : label}
    </button>
  );
}

export function EmptyState({ icon, title, text, children }: { icon: IconName; title: string; text: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <Icon name={icon} size={32} className="empty-icon" />
      <h2 className="empty-title">{title}</h2>
      <p className="empty-text">{text}</p>
      {children}
    </div>
  );
}

export interface MenuItem {
  /** Tells apart items with the same label, such as two devices with one name. */
  readonly key?: string;
  readonly label: string;
  readonly icon?: IconName;
  readonly description?: string;
  /** An action that cannot be undone. */
  readonly danger?: boolean;
  readonly run: () => void;
}

export interface MenuSection {
  readonly label?: string;
  readonly items: readonly MenuItem[];
}

/** Keeps a menu this far from the window's edges. */
const menuMargin = 8;

/**
 * A menu at a point in the window, kept inside it: arrow keys move, Enter chooses, and Esc, Tab or a
 * click elsewhere closes it. Focus returns where it was.
 */
export function Menu({
  at,
  label,
  sections,
  onClose,
}: {
  at: { readonly x: number; readonly y: number };
  label: string;
  sections: readonly MenuSection[];
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null);
  useEffect(() => {
    close.current = onClose;
  });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const left = Math.max(menuMargin, Math.min(at.x, window.innerWidth - width - menuMargin));
    const below = at.y + height + menuMargin <= window.innerHeight;
    setPlace({ left, top: below ? at.y : Math.max(menuMargin, at.y - height) });
  }, [at.x, at.y]);
  useEffect(() => {
    const opener = document.activeElement;
    ref.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    const away = (e: PointerEvent) => {
      if (!(e.target instanceof Node) || !ref.current?.contains(e.target)) close.current();
    };
    const leave = () => close.current();
    document.addEventListener("pointerdown", away, true);
    window.addEventListener("blur", leave);
    window.addEventListener("resize", leave);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      window.removeEventListener("blur", leave);
      window.removeEventListener("resize", leave);
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  }, []);
  const onKeyDown = (e: KeyboardEvent) => {
    const items = [...(ref.current?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? [])];
    const index = items.findIndex((item) => item === document.activeElement);
    const move = (to: number) => items[(to + items.length) % items.length]?.focus();
    switch (e.key) {
      case "ArrowDown":
        move(index + 1);
        break;
      case "ArrowUp":
        move(index < 0 ? -1 : index - 1);
        break;
      case "Home":
        move(0);
        break;
      case "End":
        move(-1);
        break;
      case "Escape":
      case "Tab":
        close.current();
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  };
  return createPortal(
    <div
      ref={ref}
      className="menu"
      role="menu"
      aria-label={label}
      style={place ?? { left: at.x, top: at.y, visibility: "hidden" }}
      onKeyDown={onKeyDown}
      // A portal passes React events on to the component that opened it, which is often a message
      // that reacts to presses and right clicks of its own.
      onPointerDown={(e) => e.stopPropagation()}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      {sections.map((section, index) => (
        <div key={section.label ?? index} className="menu-section" role="group" aria-label={section.label}>
          {section.label !== undefined && (
            <div className="menu-heading" aria-hidden="true">
              {section.label}
            </div>
          )}
          {section.items.map((item) => (
            <button
              key={item.key ?? item.label}
              type="button"
              role="menuitem"
              tabIndex={-1}
              title={item.description}
              aria-description={item.description}
              className={item.danger ? "menu-item is-danger" : "menu-item"}
              onClick={() => {
                close.current();
                item.run();
              }}
            >
              {item.icon && <Icon name={item.icon} />}
              <span className="menu-label">{item.label}</span>
            </button>
          ))}
        </div>
      ))}
    </div>,
    document.querySelector("dialog[open]") ?? document.body,
  );
}
