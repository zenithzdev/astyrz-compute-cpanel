import { motion } from 'framer-motion'
import { ArrowLeft, Server, Terminal } from 'lucide-react'
import { Link, useLocation } from 'react-router-dom'
import { Button, Card } from '../ui'

/**
 * One page for every miss: an unknown URL, and a route the signed-in account may not see.
 *
 * The second case is deliberate — a customer who types /admin gets the same 404 as a
 * customer who types /zzz. Returning 403 there would confirm that an operator area exists
 * and turn the URL into a probe. The API still enforces the real boundary with 403; this is
 * only what the browser is shown.
 */
export function NotFoundPage() {
  const { pathname } = useLocation()

  return (
    <div className="flex min-h-[calc(100vh-260px)] items-center justify-center py-6">
      <motion.div
        initial={{ opacity: 0, y: 8 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.3, ease: [0.22, 1, 0.36, 1] }}
        className="w-full max-w-[520px]"
      >
        <Card className="relative overflow-hidden">
          {/* faint grid so the block does not read as an empty card */}
          <div
            aria-hidden
            className="pointer-events-none absolute inset-0 opacity-[0.6]"
            style={{
              backgroundImage:
                'linear-gradient(rgba(126,90,226,0.10) 1px, transparent 1px), linear-gradient(90deg, rgba(126,90,226,0.10) 1px, transparent 1px)',
              backgroundSize: '28px 28px',
            }}
          />

          <div className="relative">
            <div className="flex items-baseline gap-3">
              <span className="tnum font-mono text-[52px] font-semibold leading-none tracking-[-0.04em] text-ink">
                404
              </span>
              <span className="h-[3px] w-9 rounded-full bg-accent" />
            </div>

            <h1 className="mt-4 text-[19px] font-semibold tracking-[-0.015em] text-ink">
              There is nothing at this address
            </h1>
            <p className="mt-2 text-[13px] leading-relaxed text-muted">
              The page was moved, deleted, or never existed. Nothing was changed and no action was
              taken.
            </p>

            <div className="mt-4 flex items-center gap-2 rounded-lg border border-line bg-panel px-3 py-2">
              <Terminal size={12} className="shrink-0 text-dim" />
              <code className="min-w-0 truncate font-mono text-[14.5px] text-muted">
                {pathname}
              </code>
            </div>

            <div className="mt-5 flex flex-wrap items-center gap-2">
              <Link to="/">
                <Button variant="primary">
                  <ArrowLeft size={13} /> Back to overview
                </Button>
              </Link>
              <Link to="/servers">
                <Button>
                  <Server size={13} /> Servers
                </Button>
              </Link>
            </div>

            <p className="mt-5 border-t border-line pt-4 text-[12.5px] leading-relaxed text-dim">
              If you followed a link from inside the panel, that is a bug — report the address
              above along with the time it happened.
            </p>
          </div>
        </Card>
      </motion.div>
    </div>
  )
}
