import type {
  MessageTransitionAnimator,
  SlotTransform,
  TransitionDirection,
} from './DeckTransitionAnimator'

const DURATION_MS = 300
const TRAVEL_VIEWPORTS = 0.72
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3)

/**
 * Drives a horizontal carousel transition between sibling message slots.
 * X values are viewport-width ratios and are converted to world units by the
 * message layer, keeping the motion consistent at every window size.
 */
export class SwipeTransitionAnimator implements MessageTransitionAnimator {
  private _isTransitioning = false
  private direction: TransitionDirection = 'forward'
  private startTime = 0
  private progress = 0
  private onCompleteCallback: (() => void) | null = null

  get isTransitioning(): boolean {
    return this._isTransitioning
  }

  start(direction: TransitionDirection, onComplete: () => void): void {
    this._isTransitioning = true
    this.direction = direction
    this.startTime = 0
    this.progress = 0
    this.onCompleteCallback = onComplete
  }

  cancel(): void {
    this._isTransitioning = false
    this.progress = 1
    this.onCompleteCallback = null
  }

  tick(now: number): boolean {
    if (!this._isTransitioning) return false

    if (this.startTime === 0) this.startTime = now
    this.progress = Math.min(1, (now - this.startTime) / DURATION_MS)

    if (this.progress >= 1) {
      this._isTransitioning = false
      this.onCompleteCallback?.()
      this.onCompleteCallback = null
      return false
    }

    return true
  }

  getActiveTransform(): SlotTransform {
    const t = easeOutCubic(this.progress)
    const startX = this.direction === 'forward' ? TRAVEL_VIEWPORTS : -TRAVEL_VIEWPORTS

    return {
      x: startX * (1 - t),
      z: 0,
      scale: 0.98 + 0.02 * t,
      opacity: t,
    }
  }

  getTransitTransform(): SlotTransform {
    const t = easeOutCubic(this.progress)
    const endX = this.direction === 'forward' ? -TRAVEL_VIEWPORTS : TRAVEL_VIEWPORTS

    return {
      x: endX * t,
      z: 0,
      scale: 1 - 0.02 * t,
      opacity: 1 - t,
    }
  }
}
