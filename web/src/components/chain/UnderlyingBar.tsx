import type { ReactNode } from "react";
import { UNDERLYINGS } from "./useChainIv";

export function UnderlyingBar({
  title,
  value,
  onChange,
  note,
  children,
}: {
  title: string;
  value: string;
  onChange: (u: string) => void;
  note?: string;
  /** Extra controls rendered after the underlying toggle (e.g. axis scale). */
  children?: ReactNode;
}) {
  return (
    <div className="chain-bar">
      <span className="chain-title">{title}</span>
      <span className="chain-toggle">
        {UNDERLYINGS.map((u) => (
          <button
            key={u}
            className={"chain-btn" + (value === u ? " active" : "")}
            onClick={() => onChange(u)}
          >
            {u}
          </button>
        ))}
      </span>
      {children}
      {note && <span className="chain-note">{note}</span>}
    </div>
  );
}
