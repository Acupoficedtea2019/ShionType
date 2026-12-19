import type { ReactNode } from "react";

interface SpringCollapseProps {
  open: boolean;
  className?: string;
  children: ReactNode;
}

export function SpringCollapse({ open, className, children }: SpringCollapseProps) {
  return (
    <div
      className={`wx-spring-collapse${open ? " open" : ""}${className ? ` ${className}` : ""}`}
      aria-hidden={!open}
    >
      <div className="wx-spring-collapse-inner">
        <div className="wx-spring-collapse-body">{children}</div>
      </div>
    </div>
  );
}

interface BubbleExpandButtonProps {
  open: boolean;
  onToggle: () => void;
  expandLabel: string;
  collapseLabel: string;
  className?: string;
}

export function BubbleExpandButton({
  open,
  onToggle,
  expandLabel,
  collapseLabel,
  className,
}: BubbleExpandButtonProps) {
  const label = open ? collapseLabel : expandLabel;
  return (
    <button
      type="button"
      className={`wx-bubble-toggle${open ? " open" : ""}${className ? ` ${className}` : ""}`}
      aria-expanded={open}
      aria-label={label}
      title={label}
      onClick={(e) => {
        e.stopPropagation();
        onToggle();
      }}
    >
      <svg
        width="14"
        height="14"
        viewBox="0 0 16 16"
        fill="none"
        aria-hidden="true"
      >
        <path
          d="M4 6l4 4 4-4"
          stroke="currentColor"
          strokeWidth="1.9"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    </button>
  );
}
