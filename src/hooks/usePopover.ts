import { useCallback, useEffect, useRef, useState } from "react";
import { IS_MACOS } from "../lib/platform";
import { cn } from "../utils";

interface Options {
  /** Lets the host lift the element that holds the popover above its siblings. */
  onOpenChange?: (open: boolean) => void;
  /** A dialog is open on top: Escape and clicks belong to that one. */
  covered?: boolean;
  /** Size of the menu in CSS px, to place it where it fits on the page. */
  width?: number;
  maxHeight?: number;
  /** The edge of the trigger the menu lines up with, where there is room. */
  align?: "left" | "right";
}

const MARGIN = 12;
/** The window's drag bar covers the top of the page. */
const TOP_BAR = IS_MACOS ? 28 : 0;

/**
 * Open state of a menu that closes on Escape or a click outside. `containerRef`
 * goes on the element that holds both the trigger and the menu; `menuClassName`
 * and `maxHeight` place the menu below it, or where it fits.
 */
export function usePopover({ onOpenChange, covered = false, width = 0, maxHeight = 0, align = "right" }: Options = {}) {
  const [open, setOpen] = useState(false);
  const [placement, setPlacement] = useState({ upward: false, rightward: align === "left", maxHeight });
  const containerRef = useRef<HTMLDivElement>(null);
  const openChangeRef = useRef(onOpenChange);

  useEffect(() => {
    openChangeRef.current = onOpenChange;
  }, [onOpenChange]);

  const setOpenState = useCallback((next: boolean) => {
    const container = containerRef.current;
    // A dialog or a drawer is outside the page and has the window to itself.
    const page = container?.closest<HTMLElement>("[data-page]") ?? document.body;
    if (next && container) {
      const rect = container.getBoundingClientRect();
      const area = page.getBoundingClientRect();
      // The text size setting zooms the page; whether rects include that
      // depends on the browser, so convert them to CSS px by measuring.
      const px = page.offsetWidth / area.width || 1;
      const below = (area.bottom - rect.bottom) * px - MARGIN;
      const above = (rect.top - area.top) * px - TOP_BAR - MARGIN;
      const upward = below < maxHeight && above > below;
      setPlacement({
        upward,
        rightward: align === "left"
          ? (area.right - rect.left) * px - MARGIN >= width
          : (rect.right - area.left) * px - MARGIN < width,
        maxHeight: Math.min(maxHeight, Math.max(upward ? above : below, 0)),
      });
    }
    setOpen(next);
  }, [align, maxHeight, width]);

  // Only a menu that is open reports that it closes, also by unmounting:
  // another one may be the open one.
  useEffect(() => {
    if (!open) return;
    openChangeRef.current?.(true);
    return () => openChangeRef.current?.(false);
  }, [open]);

  useEffect(() => {
    if (!open || covered) return;
    const handlePointer = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setOpenState(false);
      }
    };
    const handleEscape = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      // The open menu consumes this Escape: it must not also reach the window
      // listeners behind it (multi-select mode would exit and drop the selection).
      e.stopPropagation();
      setOpenState(false);
    };
    document.addEventListener("mousedown", handlePointer);
    document.addEventListener("keydown", handleEscape);
    return () => {
      document.removeEventListener("mousedown", handlePointer);
      document.removeEventListener("keydown", handleEscape);
    };
  }, [open, covered, setOpenState]);

  return {
    open,
    setOpen: setOpenState,
    containerRef,
    menuClassName: cn(
      "absolute z-30",
      placement.upward ? "bottom-full mb-1.5" : "top-full mt-1.5",
      placement.rightward ? "left-0" : "right-0"
    ),
    maxHeight: placement.maxHeight,
  };
}
