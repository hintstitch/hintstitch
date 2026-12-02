# Previewing a comment on a hand-drawn stroke

**Author** Frank Dietrich

**Date** 2026-12-02

## Overview

Someone reviewing a page may draw a long line, then want to explain one particular part of it. In Comment mode, highlight the whole candidate stroke and show where its numbered pin would land. The reviewer can check both the drawing and the position before opening the comment editor. The hypothesis is that this helps people attach feedback to the intended location, especially when several strokes run close together.

## Analysis

The browser SDK already lets a reviewer click a drawn line or its numbered pin to open its note. The pin starts where drawing began. Clicking the middle of the four-pixel-wide line opens the note at that original pin. Clicking the page beside the line creates a separate page note. The proposed benefit is seeing which stroke will receive the comment and choosing where along it the pin belongs. See `packages/browser/src/page-tools.ts` in the Hintstitch SDK.

For a first prototype, highlight the entire stroke with a contrasting outline and preview its existing number at the nearest point on its visible path. Keep the saved pin in place until confirmation. A segment’s nearest point may lie between sampled vertices or at an endpoint. At an exact crossing, choose the topmost stroke in drawing order. Moving onto a distinct branch should reveal the other candidate. A fully obscured stroke remains accessible through its numbered pin when that pin is reachable.

A wider target helps near misses but can capture a page note intended to sit beside the line. Compare the current hit area with a modest proximity radius. For the wider variant, prototype a visible “Place page note here” choice that retains the original pointer coordinates and works with touch. Measure whether people discover it unaided. No radius has been selected.

## Goals vs. Non-Goals

- **Goals.** Make the selected stroke and proposed pin location visible before confirmation. Preserve the ability to comment on the adjacent page and to open an existing note through its pin.
- **Non-goals.** Multiple independent notes on one drawing, threaded comments, changes to drawing geometry, and a new capture format.

## Alternatives Weighed

| Approach | Decision and reason |
| --- | --- |
| Current direct line click | Keep as the baseline. It already supports editing and adds no interaction cost for users satisfied with the initial pin. |
| Highlight the stroke and its original pin | Compare as a simpler variant. It may resolve uncertainty about ownership, but cannot express a location halfway along a long line. |
| Preview a projected pin using the current hit area | Prototype first. It isolates the value of pin placement from the effect of enlarging the hit area. |
| Expand the hit area and snap to nearby strokes | Trial separately with a free-note choice. Automatic snapping alone would make intentional adjacent comments difficult. |

## Key Decisions & Staging for Next Steps

1. **Keep one note per drawing.** Proposed behavior on confirmation moves the drawing’s existing pin to the previewed point and opens its current text for editing. Clicking the numbered pin directly continues to open it in place. Cancelling during preview leaves the pin and text intact. Capture metadata and painted screenshots include committed marks only.
2. **Use one selection rule.** Preview and confirmation must agree on both the stroke and its projected point. Let real pins and editor controls retain priority. Keep pointer movement local to a lightweight preview overlay. The current renderer rebuilds every SVG shape, so measure pointer responsiveness with the SDK’s maximum of 64 marks. Check page-to-viewport conversion after scrolling.
3. **Test touch explicitly.** Prototype contact to preview, small adjustments to select, and release to confirm. Keep the preview visible beside the finger. A scroll gesture or pointer cancellation must discard it. Test on a real touch device for accidental placement, host-page activation and a second mark from a synthesized click.
4. **Compare against direct line click before adoption.** Give participants unprompted tasks to annotate a long stroke near its far end, choose one of two crossing or neighboring strokes, edit an existing note, and place a free note just beside a line. Counterbalance variants and repeat on mouse and touch. Record first-attempt target accuracy, distance from the requested location, unintended attachments, retries and time. Advance the projected preview if it improves location accuracy without an observed regression in free-note or existing-note tasks. Widen the radius only if it separately improves acquisition. Set quantitative thresholds before collecting results. These are proposed tests and success criteria.
