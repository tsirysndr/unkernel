// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Pooya Parsa <pooya@pi0.io>
// The wterm wiring the desktop's terminals use, copied from web/src/wterms.ts
// (setTermFont, TERM_OPTIONS, ctrlCInterrupts) and web/src/wm.ts (APPLE):
// the page does not import from web/.
import type { GhosttyCore } from "@wterm/ghostty";
import type { WTerm } from "@wterm/dom";

/** An Apple device (Ctrl-C is never copy there; ⌘C is). */
export const APPLE =
    /Mac|iPhone|iPad|iPod/.test(navigator.platform) ||
    (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);

/** wterm's font: it takes the row height from --term-row-height, not from the font, so set both, at wterm's own ratio. */
export function setTermFont(el: HTMLElement, px: number): void {
    el.style.setProperty("--term-font-size", `var(--sandbox-font-size, ${px}px)`);
    el.style.setProperty("--term-row-height", `var(--sandbox-row-height, ${Math.round(px * 1.2)}px)`);
}

/** The options every terminal of the page has. */
export const TERM_OPTIONS = { scrollbackLines: 5000, cursorBlink: true } as const;

/**
 * On Apple devices Ctrl-C is never copy (⌘C is), but wterm leaves it to the
 * browser while text is selected, which does nothing with it there: drop
 * the selection first, so it sends ^C. `el` is the terminal's element.
 */
export function bindTerminal(el: HTMLElement, term: WTerm, core: GhosttyCore): () => void {
    const events = new AbortController();
    if (APPLE) el.addEventListener("keydown", (e) => {
        if (!e.ctrlKey || e.shiftKey || e.altKey || e.metaKey || e.isComposing || e.key.toLowerCase() !== "c") return;
        term.clearSelection();
        const sel = getSelection();
        if (sel?.toString()) sel.removeAllRanges();
    }, { capture: true, signal: events.signal });
    document.addEventListener("sandbox-font-loaded", () => {
        // wterm stores its initial measured row height inline. Restore the
        // configured height before it measures the grid for the new font.
        el.style.setProperty("--term-row-height", "var(--sandbox-row-height, 19px)");
        term.fit();
    }, { signal: events.signal });
    document.addEventListener("sandbox-theme-applied", () => term.setThemeColors(null), { signal: events.signal });
    return () => {
        events.abort();
        term.destroy();
        core.dispose();
    };
}

/** The terminal's size in pixels (wterm's cell variables), for the guest's winsize. */
export function termPixels(el: HTMLElement, term: WTerm): { x: number; y: number } {
    const cell = parseFloat(el.style.getPropertyValue("--term-cell-width")) || 0,
        row = parseFloat(getComputedStyle(el).getPropertyValue("--term-row-height")) || 0;
    return { x: Math.min(0xffff, Math.round(term.cols * cell)), y: Math.min(0xffff, Math.round(term.rows * row)) };
}
