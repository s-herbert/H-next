import { useLayoutEffect, useState, useRef } from 'react'
import { createStage, type StageInput } from './stage'

export function Scene({
  value,
  report,
}: {
  value: StageInput
  report: (page: number, pages: number) => void
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const renderer = useRef<ReturnType<typeof createStage> | undefined>(undefined)
  const [failed, setFailed] = useState(false)
  useLayoutEffect(() => {
    if (failed || !canvas.current) return
    try {
      const stage = createStage(canvas.current, report, () => setFailed(true))
      renderer.current = stage
      if (__VERIFY__) window.__hn = { ...window.__hn, scene: stage.inspector }
      void Promise.all(
        ['DynaPuff', 'Shantell Sans', 'Newsreader', 'Manrope'].map((name) =>
          document.fonts.load('500 36px "' + name + ' Variable"'),
        ),
      ).then(() => window.dispatchEvent(new Event('fonts-ready')))
      return () => {
        renderer.current = undefined
        stage.dispose()
      }
    } catch (error) {
      console.error('WebGL unavailable', error)
      setFailed(true)
    }
  }, [failed, report])
  useLayoutEffect(() => {
    renderer.current?.update(value)
  }, [value])
  useLayoutEffect(() => {
    if (!failed || !value.video) return
    const video = value.video
    video.classList.add('fallback-video')
    document.body.prepend(video)
    return () => {
      video.remove()
      video.classList.remove('fallback-video')
    }
  }, [failed, value.video])
  return (
    <>
      {!failed && <canvas ref={canvas} aria-hidden="true" className="stage" />}
      <div className={failed ? 'fallback-text' : 'sr-only'} aria-live="polite">
        {value.text}
      </div>
    </>
  )
}
