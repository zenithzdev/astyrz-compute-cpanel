import type { ReactNode } from 'react'
import { BrandRow } from '../brand'
import { Moon, Sun } from 'lucide-react'
import { useTheme } from '../lib/theme'

export function AuthShell({ children }: { children: ReactNode }) {
  const { theme, setTheme } = useTheme()
  return (
    <div className="auth-shell relative z-10 flex min-h-dvh flex-col">
      <header className="flex items-center justify-between px-5 py-4 sm:px-9 sm:py-6">
        <BrandRow size={34} />
        <button type="button" aria-label={`Use ${theme === 'dark' ? 'light' : 'dark'} theme`}
          onClick={() => setTheme(theme === 'dark' ? 'light' : 'dark')}
          className="grid h-11 w-11 place-items-center rounded-full border border-line bg-panel text-muted hover:text-ink">
          {theme === 'dark' ? <Sun size={18} /> : <Moon size={18} />}
        </button>
      </header>
      <main className="flex flex-1 items-center justify-center px-4 py-8 sm:pb-20">
        <div className="w-full max-w-[416px]">{children}</div>
      </main>
      <footer className="flex flex-wrap items-center justify-center gap-x-4 gap-y-1 px-6 py-5 text-[12px] text-dim">
        <span>Astyrz Compute</span>
        <span className="text-line-strong">·</span>
        <span>Customer panel</span>
      </footer>
    </div>
  )
}
