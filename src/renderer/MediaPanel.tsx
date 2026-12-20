import { useRef, useSyncExternalStore } from 'react'
import {
  AudioLines,
  Clapperboard,
  FolderPlus,
  GripVertical,
  ListMusic,
  Pause,
  Play,
  Repeat,
  Repeat1,
  Shuffle,
  SkipBack,
  SkipForward,
  Square,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react'
import type { MediaSettings } from '../shared/media'
import { Icon, Sheet } from './components'
import { useApp } from './Session'
import { clock, Waveform } from './Player'

export function MediaPanel() {
  const { decks, deck, setDeck, act, setPane } = useApp()
  const player = decks[deck]
  const { progress: p, tracks, error } = useSyncExternalStore(player.subscribe, player.snapshot)
  const track = tracks.find((t) => t.id === p.id)
  const settings = p.settings
  const drag = useRef('')
  const pick = () => void act({ type: 'pickMedia' })
  return (
    <Sheet title="Now playing" eyebrow="Media">
      <div className="segments">
        <button aria-pressed={deck === 'audio'} onClick={() => setDeck('audio')}>
          <AudioLines size={16} />
          Audio
        </button>
        <button aria-pressed={deck === 'video'} onClick={() => setDeck('video')}>
          <Clapperboard size={16} />
          Video
        </button>
      </div>
      {track ? (
        <div className="transport">
          <Waveform player={player} />
          <h3 title={track.name}>{track.name}</h3>
          {error && <p className="error">{error}</p>}
          <input
            aria-label="Seek"
            type="range"
            className="seek"
            min={0}
            max={p.duration || 1}
            value={p.time}
            step="0.05"
            onChange={(e) => player.command({ action: 'seek', value: +e.target.value })}
          />
          <div className="between time">
            <span>{clock(p.time)}</span>
            <span>{clock(p.duration)}</span>
          </div>
          <div className="transport-actions">
            <Icon
              label="Shuffle"
              active={settings.shuffle}
              icon={Shuffle}
              onClick={() => player.configure({ shuffle: !settings.shuffle })}
            />
            <Icon
              label="Previous"
              icon={SkipBack}
              onClick={() => player.command({ action: 'previous' })}
            />
            <Icon
              label={p.playing ? 'Pause' : 'Play'}
              size={24}
              icon={p.playing ? Pause : Play}
              className="play"
              onClick={() => player.command({ action: 'toggle' })}
            />
            <Icon
              label="Next"
              icon={SkipForward}
              onClick={() => player.command({ action: 'next' })}
            />
            <Icon
              label={'Repeat ' + settings.loop}
              icon={settings.loop === 'one' ? Repeat1 : Repeat}
              active={settings.loop !== 'off'}
              onClick={() =>
                player.configure({
                  loop: settings.loop === 'off' ? 'all' : settings.loop === 'all' ? 'one' : 'off',
                })
              }
            />
          </div>
          <div className="row">
            <Icon
              label={settings.muted ? 'Unmute' : 'Mute'}
              icon={settings.muted ? VolumeX : Volume2}
              onClick={() => player.configure({ muted: !settings.muted })}
            />
            <input
              aria-label="Media volume"
              type="range"
              value={settings.muted ? 0 : settings.volume}
              min="0"
              max="1"
              step=".01"
              onChange={(e) => player.configure({ volume: +e.target.value, muted: false })}
            />
            <select
              value={settings.rate}
              className="rate"
              aria-label="Playback speed"
              onChange={(e) => player.configure({ rate: +e.target.value })}
            >
              {[...new Set([0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, settings.rate])]
                .sort((a, b) => a - b)
                .map((t) => (
                  <option key={t} value={t}>
                    {t}×
                  </option>
                ))}
            </select>
            <Icon label={'Close ' + deck} icon={Square} size={16} onClick={() => player.close()} />
          </div>
          {deck === 'video' && (
            <>
              <div className="row">
                <select
                  aria-label="Video effect"
                  value={settings.effect}
                  onChange={(e) =>
                    player.configure({ effect: e.target.value as MediaSettings['effect'] })
                  }
                >
                  <option value="none">Natural</option>
                  <option value="dream">Soft light</option>
                  <option value="chroma">RGB shift</option>
                  <option value="scanline">Scanlines</option>
                  <option value="swirl">Swirl</option>
                </select>
                <button
                  className="subtle"
                  onClick={() =>
                    player.configure({ fit: settings.fit === 'cover' ? 'contain' : 'cover' })
                  }
                >
                  {settings.fit === 'cover' ? 'Fit video' : 'Fill view'}
                </button>
              </div>
              <label className="field">
                <span>
                  Audio delay <output>{settings.delay.toFixed(2)} s</output>
                </span>
                <input
                  type="range"
                  aria-label="Audio delay"
                  value={settings.delay}
                  min={0}
                  max={2}
                  step={0.02}
                  onChange={(e) => player.configure({ delay: +e.target.value })}
                />
              </label>
            </>
          )}
        </div>
      ) : (
        <div className="empty">
          <ListMusic size={31} />
          <p>Add local media or drop files into the scene.</p>
        </div>
      )}
      <div className="between">
        <h3>
          Playlist <em>{tracks.length}</em>
        </h3>
        <button className="subtle" onClick={pick}>
          <FolderPlus size={17} />
          Add files
        </button>
      </div>
      <div className="tracks">
        {tracks.map((t, i) => (
          <div
            key={t.id}
            draggable
            onDragStart={(e) => {
              e.dataTransfer.setData('text/track', t.id)
              drag.current = t.id
            }}
            onDragOver={(e) => {
              if (drag.current) e.preventDefault()
            }}
            onDrop={(e) => {
              e.preventDefault()
              e.stopPropagation()
              if (drag.current) void act({ type: 'reorder', id: drag.current, before: t.id })
              drag.current = ''
            }}
            onDragEnd={() => {
              drag.current = ''
            }}
            className={'track ' + (t.id === p.id ? 'current' : '')}
          >
            <GripVertical size={15} />
            <button onClick={() => player.command({ action: 'select', id: t.id })}>
              {p.playing && t.id === p.id ? (
                <AudioLines size={16} />
              ) : (
                <span>{String(i + 1).padStart(2, '0')}</span>
              )}
              <b>{t.name}</b>
            </button>
            <Icon
              size={15}
              label={'Remove ' + t.name}
              icon={X}
              onClick={() => void act({ type: 'removeTrack', id: t.id })}
            />
          </div>
        ))}
      </div>
      <button className="subtle" onClick={() => setPane('queue')}>
        <AudioLines size={16} />
        Speech queue
      </button>
    </Sheet>
  )
}
