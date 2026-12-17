import type { ReactNode } from "react";
import { InlineError } from "../controls/controls";

/** One setting: its words, its failure when the host refused it, and its control. */
export function Row({
  title,
  description,
  error,
  children,
  wide,
}: {
  title: string;
  description?: ReactNode;
  error?: string | null;
  children?: ReactNode;
  wide?: boolean;
}) {
  return (
    <div className={wide ? "row is-wide" : "row"}>
      <div className="row-text">
        <span className="row-title">{title}</span>
        {description && <span className="row-description">{description}</span>}
        <InlineError text={error ?? null} />
      </div>
      {children && <div className="row-control">{children}</div>}
    </div>
  );
}
