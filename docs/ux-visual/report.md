# UI/UX design report — ASTYRZ Compute panel

## What professional design means here

The panel is a **client-facing hosting control panel**, not a generic SaaS dashboard. A
professional control panel should feel like a calm, dense, trustworthy operations tool:
clear surfaces, obvious grouping, strong typography hierarchy, predictable layout, and
real state communication. The visual rules below are now applied consistently.

## Design principles applied

1. **Layered surfaces, not flat mush**
   - Page canvas, side chrome, and cards are three distinct layers.
   - Cards use panel fill + hairline border + restrained shadow; the canvas is darker, so cards read as objects on a surface.
   - Inputs sit slightly raised on cards and lighten on focus, so forms do not blend into the card.

2. **Grouping by purpose**
   - One primary content card per section, not a pile of nested boxes.
   - Key–value rows and lists use hairline dividers, not extra boxes inside cards.
   - Metrics use compact bordered cards; lists and tables sit inside one larger card.

3. **Consistent 8-ish-point spacing rhythm**
   - 16–24px card padding, 16–24px gaps between cards, 12–16px internal group spacing.
   - No random half-gaps; hover/focus uses the same radius family.

4. **Hierarchy by weight, not decoration**
   - Page title → section title → card title → label → value → caption.
   - Numerals are tabular; labels are small uppercase muted; values are bright.
   - One accent colour for primary action and active state; status colours only where meaningful.

5. **Empty states are designed, not filler**
   - Empty states explain what will appear and offer the next action.
   - No giant placeholder boxes; no contradictory copy.

6. **Small targets are still targets**
   - Text links and icon buttons get a ≥24px interactive height and hover affordance.

## Implementation changes

- Global surface tokens and card shadow restored/normalised.
- `Card` is the single panel primitive; `Stat` is a compact bordered KPI card.
- Dashboard now uses: 4 KPI cards → left column (Fleet + Recent activity) → right column (Infrastructure + Resource usage).
- Server list cards got internal separators so label/value and resource rows are distinct.
- Server overview: removed duplicated OS hostname row, duplicate state badges, hidden meaningless `—` rows, explicit no-data chart state, clearer uptime state.
- Account settings: logical two-column grouping (Appearance/Password vs Profile/2FA), full-width Sessions, password placeholders, flat session rows with tooltips.
- Support empty state: single coherent card instead of contradictory list/detail panes.
- Servers empty state: copy no longer contradicts the active filter and offers the right action.
- Small text targets got proper hit areas.

## Verification

- `npm run build` passes.
- Layout audits on `/`, `/servers`, `/activity`, `/account`, `/support`, `/billing`, `/admin` and 20 server sections: no overlap, no offscreen primary action, no remaining small targets on audited routes.
- Vision review on desktop, mobile and light theme confirms layered cards, clear hierarchy and no box-soup or flat-soup feel.
- Remaining lower-priority work: fill more content into very sparse pages (billing, admin attention), and further contrast tuning of some muted labels.
