import { easeOutExpo } from './easing'

export type TransitionDirection = 'forward' | 'backward'

export interface SlotTransform {
  /** Horizontal offset as a ratio of the viewport width. */
  x: number
  z: number
  scale: number
  opacity: number
}

export interface MessageTransitionAnimator {
  readonly isTransitioning: boolean
  start: (direction: TransitionDirection, onComplete: () => void) => void
  cancel: () => void
  tick: (now: number) => boolean
  getActiveTransform: () => SlotTransform
  getTransitTransform: () => SlotTransform
}

const DURATION_MS = 350

// Z-depth values for transition endpoints
const FAR_Z = -5 // "behind" the camera plane — appears small
const NEAR_Z = 5 // "in front" — appears large
const REST_Z = 0 // normal viewing position

/**
 * Drives z-scroll deck transitions between message text slots.
 *
 * Forward (older→newer):
 *   Incoming: z=-5 → 0, scale 0.5 → 1, opacity 0 → 1
 *   Outgoing: z=0 → 5, scale 1 → 2, opacity 1 → 0
 *
 * Backward (newer→older):
 *   Incoming: z=5 → 0, scale 2 → 1, opacity 0 → 1
 *   Outgoing: z=0 → -5, scale 1 → 0.5, opacity 1 → 0
 */
export class DeckTransitionAnimator implements MessageTransitionAnimator {
  private _isTransitioning = false
  private direction: TransitionDirection = 'forward'
  private startTime = 0
  private progress = 0
  private onCompleteCallback: (() => void) | null = null

  get isTransitioning(): boolean {
    return this._isTransitioning
  }

  /** Start a transition. Returns immediately — call tick() each frame. */
  start(direction: TransitionDirection, onComplete: () => void): void {
    this._isTransitioning = true
    this.direction = direction
    this.startTime = 0 // will be set on first tick
    this.progress = 0
    this.onCompleteCallback = onComplete
  }

  /** Cancel a running transition (e.g. rapid navigation). */
  cancel(): void {
    this._isTransitioning = false
    this.progress = 1
    this.onCompleteCallback = null
  }

  /**
   * Advance the transition. Call once per RAF frame.
   * Returns true while the transition is active.
   */
  tick(now: number): boolean {
    if (!this._isTransitioning) return false

    if (this.startTime === 0) {
      this.startTime = now
    }

    const elapsed = now - this.startTime
    this.progress = Math.min(1, elapsed / DURATION_MS)

    if (this.progress >= 1) {
      this._isTransitioning = false
      this.onCompleteCallback?.()
      this.onCompleteCallback = null
      return false
    }

    return true
  }

  /** Get the transform for the incoming (active) slot. */
  getActiveTransform(): SlotTransform {
    const t = easeOutExpo(this.progress)

    if (this.direction === 'forward') {
      // Incoming starts far (small), moves to rest
      return {
        x: 0,
        z: FAR_Z + (REST_Z - FAR_Z) * t,
        scale: 0.5 + 0.5 * t,
        opacity: t,
      }
    } else {
      // Incoming starts near (large), moves to rest
      return {
        x: 0,
        z: NEAR_Z + (REST_Z - NEAR_Z) * t,
        scale: 2 - 1 * t,
        opacity: t,
      }
    }
  }

  /** Get the transform for the outgoing (transit) slot. */
  getTransitTransform(): SlotTransform {
    const t = easeOutExpo(this.progress)

    if (this.direction === 'forward') {
      // Outgoing moves from rest to near (large), fades out
      return {
        x: 0,
        z: REST_Z + (NEAR_Z - REST_Z) * t,
        scale: 1 + 1 * t,
        opacity: 1 - t,
      }
    } else {
      // Outgoing moves from rest to far (small), fades out
      return {
        x: 0,
        z: REST_Z + (FAR_Z - REST_Z) * t,
        scale: 1 - 0.5 * t,
        opacity: 1 - t,
      }
    }
  }
}
