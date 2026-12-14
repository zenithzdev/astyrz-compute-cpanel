import lockup from './assets/brand/lockup.png'
import lockup2x from './assets/brand/lockup@2x.png'
import mark from './assets/brand/mark-64.png'
import mark2x from './assets/brand/mark-180.png'

/**
 * The uploaded brand mark. Red parts were hue-shifted to the panel's violet so the logo and
 * the interface agree; the silver wordmark is untouched. Files live in src/assets so Vite
 * fingerprints them and serves them from /assets, which is the only path the API exposes.
 */
export function BrandMark({ size = 26, className = '' }: { size?: number; className?: string }) {
  return (
    <img
      src={mark}
      srcSet={`${mark} 1x, ${mark2x} 2x`}
      width={size}
      height={size}
      alt=""
      aria-hidden="true"
      draggable={false}
      className={`shrink-0 self-start select-none object-contain ${className}`}
      style={{ width: size, height: size }}
    />
  )
}

export function BrandLockup({
  height = 54,
  className = '',
}: {
  height?: number
  className?: string
}) {
  return (
    <img
      src={lockup}
      srcSet={`${lockup} 1x, ${lockup2x} 2x`}
      height={height}
      alt="ASTYRZ"
      draggable={false}
      // self-start: a flex column would otherwise stretch the img and centre the artwork
      className={`select-none self-start object-contain ${className}`}
      style={{ height, width: 'auto' }}
    />
  )
}

/** Mark plus the product name, for tight chrome such as the sidebar. */
export function BrandRow({ size = 26 }: { size?: number }) {
  return (
    <span className="flex items-center gap-2.5">
      <BrandMark size={size} />
      <span className="text-[15px] font-semibold tracking-[-0.01em] text-ink">
        Astyrz<span className="text-accentInk">.</span>Compute
      </span>
    </span>
  )
}
