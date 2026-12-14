import { AnimatePresence, motion, useReducedMotion } from 'framer-motion'
import type { ReactNode } from 'react'

export const EASE: [number, number, number, number] = [0.22, 1, 0.36, 1]

/**
 * One motion language for every screen: leave upward with a fade, arrive from below.
 * The outgoing page is removed before the new one appears (mode="wait") so the two
 * never overlap and the layout never jumps.
 */
export function PageFade({ children, id }: { children: ReactNode; id: string }) {
  const reduce = useReducedMotion()
  return (
    <AnimatePresence mode="wait" initial={false}>
      <motion.div
        key={id}
        initial={reduce ? { opacity: 0 } : { opacity: 0, y: 7 }}
        animate={reduce ? { opacity: 1 } : { opacity: 1, y: 0 }}
        exit={reduce ? { opacity: 0 } : { opacity: 0, y: -4 }}
        transition={{ duration: reduce ? 0.1 : 0.2, ease: EASE }}
        style={{ willChange: 'opacity, transform' }}
      >
        {children}
      </motion.div>
    </AnimatePresence>
  )
}

/** The outgoing half of a page change, used when the parent already owns the fade. */
export function FadeSlot({ children, id }: { children: ReactNode; id: string }) {
  const reduce = useReducedMotion()
  return (
    <AnimatePresence mode="wait" initial={false}>
      <motion.div
        key={id}
        initial={reduce ? { opacity: 0 } : { opacity: 0, x: 8 }}
        animate={reduce ? { opacity: 1 } : { opacity: 1, x: 0 }}
        exit={reduce ? { opacity: 0 } : { opacity: 0, x: -6 }}
        transition={{ duration: reduce ? 0.1 : 0.17, ease: EASE }}
      >
        {children}
      </motion.div>
    </AnimatePresence>
  )
}
