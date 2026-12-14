/** @type {import('tailwindcss').Config} */

/*
 * Astyrz design tokens — light theme.
 *
 * Surfaces are white and quiet grey; type is near-black; one purple accent carries
 * every interactive state. Components must use these tokens, never raw hex values,
 * so the whole panel re-themes from this file plus styles.css alone.
 */
export default {
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  theme: {
    extend: {
      colors: {
        // Every colour is a CSS variable so both themes come from one palette definition in
        // styles.css. `<alpha-value>` keeps opacity modifiers (bg-ok/10) working.
        canvas: 'rgb(var(--c-canvas) / <alpha-value>)',
        side: 'rgb(var(--c-side) / <alpha-value>)',
        panel: 'rgb(var(--c-panel) / <alpha-value>)',
        raised: 'rgb(var(--c-raised) / <alpha-value>)',
        hover: 'rgb(var(--c-hover) / <alpha-value>)',
        line: 'rgb(var(--c-line) / <alpha-value>)',
        'line-strong': 'rgb(var(--c-line-strong) / <alpha-value>)',
        ink: 'rgb(var(--c-ink) / <alpha-value>)',
        muted: 'rgb(var(--c-muted) / <alpha-value>)',
        dim: 'rgb(var(--c-dim) / <alpha-value>)',
        accent: 'rgb(var(--c-accent) / <alpha-value>)',
        accentHi: 'rgb(var(--c-accent-hi) / <alpha-value>)',
        accentInk: 'rgb(var(--c-accent-ink) / <alpha-value>)',
        'accent-soft': 'rgb(var(--c-accent-soft) / <alpha-value>)',
        ok: 'rgb(var(--c-ok) / <alpha-value>)',
        warn: 'rgb(var(--c-warn) / <alpha-value>)',
        bad: 'rgb(var(--c-bad) / <alpha-value>)',
        // Text that sits on a filled accent/bad background.
        'on-accent': 'rgb(var(--c-on-accent) / <alpha-value>)',
      },
      fontFamily: {
        sans: [
          'Geist',
          'ui-sans-serif',
          'system-ui',
          '-apple-system',
          'Segoe UI',
          'sans-serif',
        ],
        mono: ['Geist Mono', 'ui-monospace', 'SFMono-Regular', 'Menlo', 'Consolas', 'monospace'],
      },
      fontSize: {
        '2xs': ['11px', { lineHeight: '15px', letterSpacing: '0.05em' }],
      },
      boxShadow: {
        // A card is defined by its border first; the shadow only lifts it off the canvas.
        card: '0 1px 2px 0 rgba(23,23,27,0.05)',
        lift: '0 3px 10px -2px rgba(23,23,27,0.1)',
        overlay: '0 16px 44px -12px rgba(23,23,27,0.28)',
        inset: 'inset 0 1px 2px rgba(23,23,27,0.06)',
        focus: '0 0 0 3px rgba(126,90,226,0.25)',
      },
      borderRadius: {
        none: '0px',
        sm: '4px',
        DEFAULT: '6px',
        md: '8px',
        lg: '10px',
        xl: '10px',
        '2xl': '12px',
        '3xl': '14px',
        xl2: '12px',
        xl3: '14px',
      },
      transitionTimingFunction: { spring: 'cubic-bezier(0.22, 1, 0.36, 1)' },
    },
  },
  plugins: [],
}
