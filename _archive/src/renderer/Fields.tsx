import type { ReactNode } from 'react'
export function Toggle({
  label,
  on,
  change,
  detail,
  disabled = false,
}: {
  label: string
  on: boolean
  change: (on: boolean) => void
  detail?: string
  disabled?: boolean
}) {
  return (
    <label className="toggle">
      <span>
        {label}
        {detail && <small>{detail}</small>}
      </span>
      <input
        disabled={disabled}
        type="checkbox"
        aria-label={label}
        checked={on}
        onChange={(e) => change(e.target.checked)}
      />
      <b />
    </label>
  )
}
export function Slider({
  label,
  value,
  min,
  max,
  step = 1,
  change,
  output,
}: {
  label: string
  value: number
  min: number
  max: number
  step?: number
  change: (n: number) => void
  output?: string
}) {
  return (
    <label className="field">
      <span>
        {label}
        <output>{output ?? value}</output>
      </span>
      <input
        type="range"
        aria-label={label}
        min={min}
        max={max}
        step={step}
        value={value}
        onChange={(e) => change(+e.target.value)}
      />
    </label>
  )
}
export function Field({
  label,
  children,
  detail,
}: {
  label: string
  children: ReactNode
  detail?: string
}) {
  return (
    <label className="field">
      <span>{label}</span>
      {children}
      {detail && <small>{detail}</small>}
    </label>
  )
}
