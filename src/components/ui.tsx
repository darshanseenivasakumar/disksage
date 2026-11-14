// Small shared building blocks.
import type { ReactNode } from "react";
import type { Tier } from "../lib/api";
import { TIER_INFO } from "../lib/format";

export function TierBadge({ tier }: { tier: Tier | null | undefined }) {
  if (!tier) return null;
  const info = TIER_INFO[tier];
  return (
    <span
      className={`inline-flex shrink-0 items-center gap-1 rounded border px-1.5 py-px text-[10px] font-semibold uppercase tracking-wide ${info.soft} ${info.text}`}
      title={info.hint}
    >
      <span className={`h-1.5 w-1.5 rounded-full ${info.bg}`} />
      {info.label}
    </span>
  );
}

export function TierDot({ tier }: { tier: Tier | null | undefined }) {
  return (
    <span
      className={`h-2 w-2 shrink-0 rounded-sm ${tier ? TIER_INFO[tier].bg : "bg-zinc-600"}`}
      title={tier ? TIER_INFO[tier].label : undefined}
    />
  );
}

type ButtonKind = "primary" | "ghost" | "danger";

const BUTTON_STYLE: Record<ButtonKind, string> = {
  primary: "bg-teal-500 font-semibold text-zinc-950 hover:bg-teal-400",
  ghost: "border border-zinc-700 text-zinc-200 hover:bg-zinc-800",
  danger: "border border-rose-500/60 font-medium text-rose-300 hover:bg-rose-500/10",
};

export function Button({
  kind = "ghost",
  className = "",
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & { kind?: ButtonKind }) {
  return (
    <button
      type="button"
      {...props}
      className={`rounded-md px-3 py-1.5 transition-colors disabled:cursor-not-allowed disabled:opacity-40 ${BUTTON_STYLE[kind]} ${className}`}
    />
  );
}

export function Card({ title, children, right }: { title?: string; children: ReactNode; right?: ReactNode }) {
  return (
    <section className="rounded-lg border border-zinc-800 bg-zinc-900 p-4">
      {(title || right) && (
        <div className="mb-3 flex items-center justify-between gap-3">
          <h2 className="text-sm font-semibold text-zinc-100">{title}</h2>
          {right}
        </div>
      )}
      {children}
    </section>
  );
}

export function Modal({
  title,
  onClose,
  children,
  wide = false,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
}) {
  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/60 p-6"
      onMouseDown={(event) => event.target === event.currentTarget && onClose()}
    >
      <div
        className={`flex max-h-full w-full flex-col rounded-xl border border-zinc-700 bg-zinc-900 shadow-2xl ${
          wide ? "max-w-4xl" : "max-w-xl"
        }`}
      >
        <div className="flex items-center justify-between border-b border-zinc-800 px-5 py-3">
          <h2 className="text-sm font-semibold text-zinc-100">{title}</h2>
          <button type="button" onClick={onClose} className="text-zinc-500 hover:text-zinc-200" aria-label="Close">
            ✕
          </button>
        </div>
        <div className="flex min-h-0 flex-1 flex-col overflow-auto px-5 py-4">{children}</div>
      </div>
    </div>
  );
}

export function Toggle({ on, onChange, label }: { on: boolean; onChange: (on: boolean) => void; label: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      onClick={() => onChange(!on)}
      className={`relative h-5 w-9 shrink-0 rounded-full transition-colors ${on ? "bg-teal-500" : "bg-zinc-700"}`}
    >
      <span
        className={`absolute top-0.5 h-4 w-4 rounded-full bg-white transition-all ${on ? "left-4.5" : "left-0.5"}`}
      />
    </button>
  );
}

export function EmptyState({ children }: { children: ReactNode }) {
  return <div className="flex flex-1 items-center justify-center p-8 text-center text-zinc-500">{children}</div>;
}
