import type { ReactNode } from 'react'
import { BrandRow } from '../brand'

export function AuthShell({ children }: { children: ReactNode }) {
  return (
    <div className="relative z-10 flex min-h-screen flex-col">
      <header className="flex items-center justify-between px-6 py-5 sm:px-8">
        <BrandRow size={38} />
        <span className="flex items-center gap-2 text-[11.5px] text-dim">
          <span className="h-1.5 w-1.5 rounded-full bg-ok" />
          Control plane online
        </span>
      </header>
      <main className="flex flex-1 items-center justify-center px-5 pb-20">
        <div className="w-full max-w-[420px]">{children}</div>
      </main>
      <footer className="flex flex-wrap items-center justify-center gap-x-4 gap-y-1 px-6 py-5 text-[12px] text-dim">
        <span>Astyrz Compute</span>
        <span className="text-line-strong">·</span>
        <span>Control plane v1</span>
        <span className="text-line-strong">·</span>
        <span>All actions are audited</span>
      </footer>
    </div>
  )
}
