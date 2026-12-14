/*
 * Server metrics charts. Isolated in their own module so recharts (and d3) live in a
 * separate bundle that is fetched only when a chart is actually rendered — the overview
 * and monitoring sections stay interactive while this chunk streams in.
 */
import {
  Area,
  AreaChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts'
import { Timer } from 'lucide-react'
import type { RrdPoint } from '../../lib/api'
import { useTheme } from '../../lib/theme'
import { Card, EmptyState, SectionTitle, Skeleton } from '../../ui'

/** Chart colours come from the same CSS variables as the rest of the UI, so flipping the
 *  theme re-colours axes, grid and tooltip without a second palette to maintain. */
function chartPalette() {
  const read = (name: string, fallback: string) => {
    if (typeof window === 'undefined') return fallback
    const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim()
    return v ? `rgb(${v})` : fallback
  }
  return {
    accent: read('--c-accent', '#7E5AE2'),
    secondary: read('--c-dim', '#8A8B94'),
    grid: read('--c-line', 'rgba(23,23,27,0.08)'),
    tick: read('--c-dim', '#6F707A'),
    tooltipBg: read('--c-panel', '#FFFFFF'),
    tooltipBorder: read('--c-line-strong', '#D4D5DB'),
    tooltipInk: read('--c-ink', '#17171B'),
    tooltipMuted: read('--c-muted', '#5B5C66'),
  }
}

/** Reading the theme value makes the chart re-render after a switch. */
function useChart() {
  useTheme()
  return chartPalette()
}

function axisTime(value: number | string, range: string): string {
  const date = new Date(Number(value) * 1000)
  if (Number.isNaN(date.getTime())) return String(value)
  if (range === 'hour' || range === 'day') {
    return date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  }
  return date.toLocaleDateString([], { month: 'short', day: 'numeric' })
}

const tooltipStyle = (p: ReturnType<typeof chartPalette>) => ({
  background: p.tooltipBg,
  border: `1px solid ${p.tooltipBorder}`,
  borderRadius: 8,
  fontSize: 11,
  color: p.tooltipInk,
  boxShadow: '0 12px 32px -12px rgba(0,0,0,0.35)',
})

/** CPU utilisation for the server overview page (1 hour of RRD samples). */
export function OverviewCpuChart({ points }: { points: RrdPoint[] }) {
  const p = useChart()
  return (
    <ResponsiveContainer width="100%" height="100%">
      <AreaChart data={points}>
        <defs>
          <linearGradient id="ovCpu" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor={p.accent} stopOpacity={0.24} />
            <stop offset="100%" stopColor={p.accent} stopOpacity={0} />
          </linearGradient>
        </defs>
        <CartesianGrid stroke={p.grid} vertical={false} />
        <XAxis
          dataKey="time"
          tick={{ fontSize: 10, fill: p.tick }}
          tickLine={false}
          axisLine={false}
          tickFormatter={(v) => axisTime(v, 'hour')}
          minTickGap={28}
        />
        <YAxis
          tick={{ fontSize: 10, fill: p.tick }}
          tickLine={false}
          axisLine={false}
          width={38}
          tickFormatter={(v) => `${v}%`}
        />
        <Tooltip
          contentStyle={tooltipStyle(p)}
          labelStyle={{ color: p.tooltipInk }}
          itemStyle={{ color: p.tooltipMuted }}
          labelFormatter={(v) => axisTime(v as number, 'hour')}
        />
        <Area
          type="monotone"
          dataKey="cpu"
          stroke={p.accent}
          strokeWidth={1.7}
          fill="url(#ovCpu)"
          name="CPU %"
        />
      </AreaChart>
    </ResponsiveContainer>
  )
}

/** One metric panel for the monitoring page, with an optional second series. */
export function MetricChart({
  title,
  points,
  dataKey,
  range,
  unit,
  secondary,
}: {
  title: string
  points: RrdPoint[] | null
  dataKey: string
  range: string
  unit: string
  secondary?: string
}) {
  const p = useChart()
  return (
    <Card>
      <SectionTitle
        hint={
          range === 'hour'
            ? '1 hour'
            : range === 'day'
              ? '24 hours'
              : range === 'week'
                ? '7 days'
                : '30 days'
        }
      >
        {title}
      </SectionTitle>
      {!points ? (
        <Skeleton className="h-[150px] w-full" />
      ) : points.length === 0 ? (
        <EmptyState
          icon={<Timer size={18} />}
          title="No data for this range"
          body="The node has not collected any samples yet."
        />
      ) : (
        <div className="h-[150px] w-full">
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={points}>
              <defs>
                <linearGradient id={`g-${dataKey}`} x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor={p.accent} stopOpacity={0.22} />
                  <stop offset="100%" stopColor={p.accent} stopOpacity={0} />
                </linearGradient>
              </defs>
              <CartesianGrid stroke={p.grid} vertical={false} />
              <XAxis
                dataKey="time"
                tick={{ fontSize: 10, fill: p.tick }}
                tickLine={false}
                axisLine={false}
                tickFormatter={(v) => axisTime(v, range)}
                minTickGap={28}
              />
              <YAxis
                tick={{ fontSize: 10, fill: p.tick }}
                tickLine={false}
                axisLine={false}
                width={44}
              />
              <Tooltip
                contentStyle={tooltipStyle(p)}
                labelStyle={{ color: p.tooltipInk }}
                itemStyle={{ color: p.tooltipMuted }}
                labelFormatter={(v) => axisTime(v as number, range)}
                formatter={(v) => `${Number(v).toFixed(1)}${unit}`}
              />
              <Area
                type="monotone"
                dataKey={dataKey}
                stroke={p.accent}
                strokeWidth={1.7}
                fill={`url(#g-${dataKey})`}
              />
              {secondary && (
                <Area
                  type="monotone"
                  dataKey={secondary}
                  stroke={p.secondary}
                  strokeWidth={1.4}
                  fill="none"
                />
              )}
            </AreaChart>
          </ResponsiveContainer>
        </div>
      )}
    </Card>
  )
}
