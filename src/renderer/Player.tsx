import { useEffect, useRef, useSyncExternalStore } from 'react'
import { Headphones, Pause, Play, SkipForward, X } from 'lucide-react'
import type { Deck } from './audio/deck'
import { useApp } from './Session'
import { Icon } from './components'

export function clock(seconds: number) {
  return Math.floor(seconds / 60) + ':' + String(Math.floor(seconds % 60)).padStart(2, '0')
}
export function Waveform({ player }: { player: Deck }) {
  const ref = useRef<HTMLCanvasElement>(null)
  const playing = useSyncExternalStore(player.subscribe, () => player.snapshot().progress.playing)
  useEffect(() => {
    const canvas = ref.current!,
      c = canvas.getContext('2d')!
    const bins = new Uint8Array(128)
    let raf = 0,
      last = 0
    function frame(now: number) {
      if (playing) {
        raf = requestAnimationFrame(frame)
        if (now > 0 && now - last < 36) return
        last = now
        player.analyser?.getByteFrequencyData(bins)
      }
      c.clearRect(0, 0, canvas.width, canvas.height)
      const count = Math.floor(canvas.width / 9)
      for (let i = 0; i < count; i++) {
        const f = i / count,
          energy = bins[Math.floor(f ** 1.5 * 98)] / 255
        const strength = energy * energy
        const height = 4 + (canvas.height - 6) * strength
        c.fillStyle = `rgba(255,${Math.floor(171 + 73 * f)},${Math.floor(140 + 90 * f)},${0.55 + strength * 0.4})`
        c.beginPath()
        c.roundRect(i * 9, (canvas.height - height) / 2, 5, height, 3)
        c.fill()
      }
    }
    frame(0)
    return () => cancelAnimationFrame(raf)
  }, [player, playing])
  return <canvas aria-hidden ref={ref} className="spectrum" width={630} height={105} />
}
export function NowPlaying() {
  const { decks, setDeck, toggle, showPlayer, setShowPlayer } = useApp()
  const audio = useSyncExternalStore(decks.audio.subscribe, decks.audio.snapshot)
  const video = useSyncExternalStore(decks.video.subscribe, decks.video.snapshot)
  const state = audio.progress.id ? audio : video
  const p = state.progress,
    player = decks[p.kind]
  const track = state.tracks.find((t) => t.id === p.id)
  if (!track) return null
  const open = () => {
    setDeck(p.kind)
    toggle('media')
  }
  return (
    <div className="mini glass">
      <Icon
        label={p.playing ? 'Pause media' : 'Resume media'}
        icon={p.playing ? Pause : Play}
        onClick={() => player.command({ action: 'toggle' })}
      />
      <button title="Show playlist" className="mini-title" onClick={open}>
        {showPlayer ? (
          <>
            <span>{track.name}</span>
            <Waveform player={player} />
          </>
        ) : (
          <Headphones size={16} />
        )}
      </button>
      {showPlayer && (
        <Icon
          label="Next track"
          icon={SkipForward}
          size={15}
          onClick={() => player.command({ action: 'next' })}
        />
      )}
      <Icon
        label={showPlayer ? 'Collapse player' : 'Expand player'}
        icon={showPlayer ? X : Headphones}
        size={14}
        onClick={() => setShowPlayer((v) => !v)}
      />
    </div>
  )
}
