import { useRef, useState, type CSSProperties, type PointerEvent } from "react";
import { cn } from "../utils";

interface Props {
  label: string;
  controls: string;
  edge: "left" | "right";
  width: number;
  minWidth: number;
  maxWidth: number;
  defaultWidth: number;
  onResize: (width: number) => void;
  onCommit: (width: number) => void;
  className?: string;
  style?: CSSProperties;
}

interface Drag {
  pointerId: number;
  startX: number;
  startWidth: number;
  lastWidth: number;
  resized: boolean;
}

export function SidebarResizeHandle({
  label, controls, edge, width, minWidth, maxWidth, defaultWidth, onResize, onCommit, className, style,
}: Props) {
  const drag = useRef<Drag | null>(null);
  const [dragging, setDragging] = useState(false);
  const direction = edge === "right" ? 1 : -1;
  const clamp = (value: number) => Math.min(maxWidth, Math.max(minWidth, Math.round(value)));

  const start = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || drag.current) return;
    event.preventDefault();
    event.currentTarget.focus({ preventScroll: true });
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = { pointerId: event.pointerId, startX: event.clientX, startWidth: width, lastWidth: width, resized: false };
    setDragging(true);
  };

  const move = (event: PointerEvent<HTMLDivElement>) => {
    const active = drag.current;
    if (!active || active.pointerId !== event.pointerId) return;
    const next = clamp(active.startWidth + direction * (event.clientX - active.startX));
    if (next === active.lastWidth) return;
    active.lastWidth = next;
    active.resized = true;
    onResize(next);
  };

  const finish = (event: PointerEvent<HTMLDivElement>) => {
    const active = drag.current;
    if (!active || active.pointerId !== event.pointerId) return;
    drag.current = null;
    setDragging(false);
    if (active.resized) onCommit(clamp(active.lastWidth));
  };

  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-controls={controls}
      aria-valuemin={minWidth}
      aria-valuemax={maxWidth}
      aria-valuenow={width}
      tabIndex={0}
      title={label}
      className={cn(
        "group absolute inset-y-0 z-20 flex w-2 cursor-col-resize touch-none select-none justify-center outline-none",
        edge === "right" ? "right-0 translate-x-1/2" : "left-0 -translate-x-1/2",
        className
      )}
      style={style}
      onPointerDown={start}
      onPointerMove={move}
      onPointerUp={(event) => { move(event); finish(event); }}
      onPointerCancel={finish}
      onLostPointerCapture={finish}
      onDoubleClick={() => onCommit(defaultWidth)}
      onKeyDown={(event) => {
        let next: number;
        switch (event.key) {
          case "ArrowLeft": next = width - direction * 16; break;
          case "ArrowRight": next = width + direction * 16; break;
          case "Home": next = minWidth; break;
          case "End": next = maxWidth; break;
          default: return;
        }
        event.preventDefault();
        onCommit(clamp(next));
      }}
    >
      <span aria-hidden="true" className={cn(
        "pointer-events-none w-px text-faint transition-colors group-focus-visible:w-0.5 group-focus-visible:bg-current",
        dragging ? "w-0.5 bg-current" : "group-hover:bg-current"
      )} />
    </div>
  );
}
