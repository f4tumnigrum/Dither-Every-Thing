import { useRef } from "react";
import { useText } from "../text";
import { clampWidth, sidebarBounds, splitterKey } from "./layout";

export interface SplitterProps {
  readonly width: number;
  readonly controls: string;
  readonly onResize: (width: number) => void;
  readonly onCollapse: () => void;
  readonly onResizing: (resizing: boolean) => void;
}

export function Splitter({ width, controls, onResize, onCollapse, onResizing }: SplitterProps) {
  const text = useText();
  const drag = useRef<{ readonly x: number; readonly width: number } | null>(null);
  const end = (): void => {
    if (drag.current !== null) {
      drag.current = null;
      onResizing(false);
    }
  };
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={text.frame.resizeSidebar}
      aria-controls={controls}
      aria-valuemin={sidebarBounds.min}
      aria-valuemax={sidebarBounds.max}
      aria-valuenow={width}
      tabIndex={0}
      className="group absolute top-(--titlebar-height) bottom-0 left-[calc(var(--sidebar-width)-4px)] z-20 w-2 cursor-col-resize outline-none"
      onKeyDown={(event) => {
        const next = splitterKey(event.key, width, event.shiftKey);
        if (next === null) {
          return;
        }
        event.preventDefault();
        if (next === "collapse") {
          onCollapse();
        } else {
          onResize(next);
        }
      }}
      onPointerDown={(event) => {
        if (event.button !== 0) {
          return;
        }
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = { x: event.clientX, width };
        onResizing(true);
      }}
      onPointerMove={(event) => {
        if (drag.current !== null) {
          onResize(clampWidth(drag.current.width + event.clientX - drag.current.x));
        }
      }}
      onPointerUp={end}
      onPointerCancel={end}
      onLostPointerCapture={end}
      onDoubleClick={() => {
        onResize(sidebarBounds.initial);
      }}
    >
      <span className="absolute inset-y-0 left-1/2 w-0.5 -translate-x-1/2 rounded-full group-focus-visible:bg-ring" />
    </div>
  );
}
