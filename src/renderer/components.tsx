import { useEffect, useRef, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { X, type LucideIcon } from 'lucide-react'
import { useApp } from './Session'

type IconProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'title'> & {
  icon: LucideIcon
  label: string
  size?: number
  active?: boolean
}
export function Icon({
  icon: Glyph,
  label,
  size = 19,
  active = false,
  className = '',
  ...props
}: IconProps) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      className={'icon ' + (active ? 'on ' : '') + className}
      {...props}
    >
      <Glyph size={size} strokeWidth={1.65} aria-hidden="true" />
    </button>
  )
}
export function Emblem({ size = 30 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 48 48" fill="none" aria-hidden="true">
      <circle cx="24" cy="24" r="15.5" stroke="currentColor" strokeWidth="1.4" />
      <ellipse
        cx="24"
        cy="24"
        rx="23.5"
        ry="6.1"
        transform="rotate(-33 24 24)"
        stroke="currentColor"
        strokeWidth="1.4"
      />
      <circle cx="37" cy="12" r="2.7" fill="currentColor" />
      <path d="M24 14Q25 23 32 24Q25 25 24 34Q23 25 16 24Q23 23 24 14" fill="currentColor" />
    </svg>
  )
}
export function Sheet({
  title,
  eyebrow,
  children,
  wide = false,
  close,
}: {
  title: string
  eyebrow?: string
  children: ReactNode
  wide?: boolean
  close?: () => void
}) {
  const { setPane } = useApp()
  const dismiss = close ?? (() => setPane(undefined))
  return (
    <section className={'sheet glass ' + (wide ? 'wide' : '')} aria-label={title} role="dialog">
      <header>
        <div>
          {eyebrow && <small>{eyebrow}</small>}
          <h2>{title}</h2>
        </div>
        <Icon icon={X} label="Close panel" onClick={dismiss} />
      </header>
      <div className="sheet-body">{children}</div>
    </section>
  )
}
export function Confirm() {
  const { modal, ask } = useApp()
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    if (modal) {
      dialog.current?.showModal()
      dialog.current?.querySelector('textarea')?.focus()
    }
  }, [modal])
  if (!modal) return null
  return (
    <dialog ref={dialog} className="glass confirm" onCancel={() => ask(undefined)}>
      <form
        onSubmit={(event) => {
          event.preventDefault()
          const text = String(new FormData(event.currentTarget).get('answer') ?? '')
          ask(undefined)
          void modal.run(text)
        }}
      >
        <h2>{modal.title}</h2>
        {modal.body && <p>{modal.body}</p>}
        {modal.input !== undefined && (
          <textarea
            name="answer"
            aria-label={modal.title}
            defaultValue={modal.input}
            placeholder={modal.hint}
            required
            rows={modal.input.length > 90 ? 7 : 3}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === 'Enter')
                e.currentTarget.form?.requestSubmit()
            }}
          />
        )}
        <footer>
          <button type="button" className="subtle" onClick={() => ask(undefined)}>
            Cancel
          </button>
          <button className={'primary ' + (modal.danger ? 'danger' : '')}>{modal.submit}</button>
        </footer>
      </form>
    </dialog>
  )
}
