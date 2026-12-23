import type { Settings } from '../../shared/settings'
type Scene = Settings['display']['scene']
type Pen = CanvasRenderingContext2D
const palettes: Record<Scene, string[]> = {
  aurora: [
    '#090f20',
    '#16213d',
    '#323754',
    '#975b69',
    '#eaa879',
    '#ffd99f',
    '#9c6c8b',
    '#29314c',
    '#151c32',
    '#0b1021',
  ],
  dusk: [
    '#190f25',
    '#391b3d',
    '#713858',
    '#cd6b65',
    '#ffab71',
    '#fff0bb',
    '#ef889c',
    '#492742',
    '#271b35',
    '#120e20',
  ],
  tide: [
    '#061822',
    '#0e3040',
    '#185263',
    '#5f938d',
    '#bcd3b7',
    '#edffd8',
    '#82e6c0',
    '#24525c',
    '#103139',
    '#061c27',
  ],
  midnight: [
    '#060916',
    '#0b1130',
    '#1c2452',
    '#514682',
    '#9386c9',
    '#dce5ff',
    '#7779ec',
    '#272a57',
    '#161c36',
    '#0b0d20',
  ],
}
function seeded(seed: number) {
  return () => {
    seed = (Math.imul(1664525, seed) + 1013904223) | 0
    return (seed >>> 0) / 4294967296
  }
}
function noise(x: number) {
  const h = (i: number) => {
    const f = Math.sin(i * 134.23 + 12.19) * 43758.545
    return f - Math.floor(f)
  }
  const i = Math.floor(x),
    t = x - i
  return h(i) + (h(i + 1) - h(i)) * t * t * (3 - 2 * t)
}
function bloom(ctx: Pen, x: number, y: number, radius: number, color: string, amount: number) {
  const grad = ctx.createRadialGradient(x, y, 0, x, y, radius)
  grad.addColorStop(0, color)
  grad.addColorStop(1, color + '00')
  ctx.globalAlpha = amount
  ctx.fillStyle = grad
  ctx.fillRect(x - radius, y - radius, radius * 2, radius * 2)
  ctx.globalAlpha = 1
}
const TAU = Math.PI * 2
function circle(c: Pen, x: number, y: number, r: number) {
  c.beginPath()
  c.arc(x, y, r, 0, TAU)
  c.fill()
}
function star(c: Pen, x: number, y: number, r: number, color: string) {
  bloom(c, x, y, r * 2.4, color, 0.14)
  c.fillStyle = color
  c.beginPath()
  for (let i = 0; i < 8; i++) {
    const a = (i * TAU) / 8
    const k = i % 2 === 0 ? r : r * 0.16
    c.lineTo(x + Math.cos(a) * k * 0.7, y + Math.sin(a) * k)
  }
  c.closePath()
  c.fill()
}
function moon(c: Pen, x: number, y: number, r: number, p: string[], rand: () => number) {
  c.save()
  c.globalCompositeOperation = 'screen'
  bloom(c, x, y, r * 3.7, p[4], 0.19)
  bloom(c, x, y, r * 1.53, p[5], 0.38)
  c.globalCompositeOperation = 'source-over'
  const body = c.createLinearGradient(x, y - r, x, y + r)
  body.addColorStop(0, '#fff2d7')
  body.addColorStop(0.55, p[5])
  body.addColorStop(1, p[4])
  c.fillStyle = body
  circle(c, x, y, r)
  c.clip()
  c.globalCompositeOperation = 'multiply'
  for (let i = 0; i < 112; i++) {
    const a = rand() * TAU,
      dist = Math.sqrt(rand()) * r
    const u = x + Math.cos(a) * dist,
      v = y + Math.sin(a) * dist
    const radius = rand() * r * 0.24
    bloom(c, u, v, radius * 1.9, p[6], rand() * 0.18)
    for (let j = 0; j < 18; j++) {
      c.fillStyle = p[3]
      c.globalAlpha = rand() * 0.043
      circle(
        c,
        u + (rand() - 0.5) * radius * 2,
        v + (rand() - 0.5) * radius * 2,
        rand() * radius * 0.5,
      )
    }
  }
  c.restore()
  // An orbit and moving points in the foreground leave the lunar limb unbroken.
  c.save()
  c.translate(x, y)
  c.rotate(-0.32)
  c.strokeStyle = p[5] + '65'
  c.lineWidth = 0.75
  c.beginPath()
  c.ellipse(0, 0, r * 2.06, r * 0.53, 0, -0.95, Math.PI + 0.93)
  c.stroke()
  star(c, r * 2.06 * Math.cos(0.57), r * 0.53 * Math.sin(0.57), r * 0.075, p[5])
  c.beginPath()
  c.arc(0, 0, r * 1.32, -2.29, -0.29)
  c.strokeStyle = p[5] + '40'
  c.stroke()
  circle(c, r * 1.32 * Math.cos(-2.29), r * 1.32 * Math.sin(-2.29), r * 0.018)
  c.restore()
}
function pine(c: Pen, x: number, y: number, size: number, rand: () => number) {
  c.beginPath()
  c.moveTo(x, y - size)
  for (const dir of [1, -1]) {
    for (let i = 1; i <= 14; i++) {
      const t = i / 14,
        extent = dir * (0.2 + 0.85 * t) * size * (0.08 + rand() * 0.09)
      c.lineTo(x + extent * 0.25, y - size * (1 - t + 0.075))
      c.lineTo(x + extent, y - size * (1 - t))
    }
    c.lineTo(x, y + 1)
    c.lineTo(x, y - size)
  }
  c.fill()
}

function observatory(c: Pen, x: number, y: number, k: number, p: string[]) {
  c.save()
  c.translate(x, y)
  c.scale(k, k)
  const wall = c.createLinearGradient(-95, -10, 54, -10)
  wall.addColorStop(0, p[7])
  wall.addColorStop(0.18, p[8])
  wall.addColorStop(1, p[9])
  c.fillStyle = wall
  c.fillRect(-85, -31, 164, 44)
  c.fillStyle = p[9]
  c.fillRect(-89, -35, 173, 5)
  c.fillRect(-53, -63, 106, 77)
  const dome = c.createLinearGradient(-58, -88, 40, -63)
  dome.addColorStop(0, p[4])
  dome.addColorStop(0.05, p[7])
  dome.addColorStop(0.55, p[8])
  dome.addColorStop(1, p[9])
  c.fillStyle = dome
  c.beginPath()
  c.arc(0, -62, 55, Math.PI, TAU)
  c.fill()
  c.strokeStyle = p[9]
  c.lineWidth = 2
  for (const w of [14, 27, 44]) {
    c.beginPath()
    c.ellipse(0, -62, w, 54, 0, Math.PI, TAU)
    c.stroke()
  }
  c.fillStyle = p[9]
  c.fillRect(-57, -65, 114, 6)
  c.save()
  c.translate(-23, -87)
  c.rotate(0.63)
  c.fillRect(-67, -7, 66, 14)
  c.fillRect(-70, -9, 6, 18)
  c.fillRect(-44, -9, 6, 18)
  c.restore()
  c.fillStyle = p[8]
  c.fillRect(-50, -57, 3, 46)
  for (const i of [-73, -63, -40, -28, -16, 10, 22, 57, 69]) {
    const h = Math.abs(i) > 50 ? -21 : -51
    c.fillStyle = i === 10 || i === -28 ? p[7] : p[5]
    c.fillRect(i, h, 4, 8)
    bloom(c, i + 2, h + 4, 16, p[4], 0.2)
  }
  c.restore()
}

/** Paint a seeded coastal skyline once per scene or size. The GL pass handles water and light. */
export function landscape(width: number, height: number, scene: Scene) {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const c = canvas.getContext('2d', { alpha: false })!
  const p = palettes[scene]
  const rand = seeded(29071)
  const h = 1000,
    w = (width / height) * h
  c.scale(height / h, height / h)
  const x = 0.704 * w,
    y = 340,
    r = Math.min(114, w * 0.09),
    horizon = 649
  const sky = c.createLinearGradient(0, 0, 0, horizon + 20)
  for (const [i, pos] of [0, 0.34, 0.62, 0.87, 1].entries()) sky.addColorStop(pos, p[i])
  c.fillStyle = sky
  c.fillRect(0, 0, w, h)
  bloom(c, x, 580, w * 0.4, p[4], 0.45)
  // Soft dust, constellations and a dispersed band of stars.
  c.globalCompositeOperation = 'screen'
  for (let i = 0; i < 320; i++) {
    const u = rand() * w,
      v = 490 - (400 * u) / w + (rand() - 0.5) * 210
    bloom(c, u, v, rand() * 96 + 18, p[6], rand() * 0.026)
  }
  c.fillStyle = '#fff4db'
  for (let i = 0; i < w * 1.55; i++) {
    const u = rand() * w,
      v = rand() * 554,
      sz = 0.24 + rand() ** 5 * 1.02
    c.globalAlpha = (0.08 + rand() * 0.7) * (1 - v / 650)
    circle(c, u, v, sz)
    if (sz > 1.14) bloom(c, u, v, sz * 6, p[5], 0.13)
    c.fillStyle = '#fff4db'
  }
  c.globalAlpha = 1
  for (const [a, b, s] of [
    [0.13, 147, 4],
    [0.402, 265, 5],
    [0.59, 181, 7],
    [0.83, 107, 4],
    [0.935, 304, 6],
    [0.52, 423, 3],
    [0.341, 85, 3],
  ])
    star(c, a * w, b, s, p[5])
  c.globalCompositeOperation = 'source-over'
  moon(c, x, y, r, p, rand)
  // Wisps of cloud streak across the bottom rim of the moon.
  for (let j = 0; j < 22; j++) {
    const u = (rand() * 0.82 + 0.2) * w,
      v = 395 + rand() * 201
    const spread = w * (0.05 + rand() * 0.2)
    c.fillStyle = j % 3 ? p[3] : p[5]
    c.globalAlpha = 0.045 + rand() * 0.08
    c.beginPath()
    c.moveTo(u - spread, v)
    for (let i = -1; i <= 1; i += 0.022)
      c.lineTo(
        u + i * spread,
        v - Math.sin((i + 1) * Math.PI) * (noise(i * 6 + j * 3) * 9 + rand() * 2),
      )
    c.lineTo(u + spread, v)
    c.fill()
  }
  c.globalAlpha = 1
  // Separate layers of terrain keep a distant sunlit pass over the water.
  for (let j = 0; j < 5; j++) {
    const floor = horizon - 8 + j * 6
    c.beginPath()
    c.moveTo(0, horizon + 28)
    for (let u = 0; u <= w + 2; u += 1.2) {
      const valley = Math.min(1, Math.abs(u - x) / 320)
      const n =
        noise(u * 0.004 + j * 584.23) * 118 +
        noise(u * 0.015 + j * 802) * 28 +
        noise(u * 0.053 + j * 31) * 9 +
        rand() * 3
      const v = floor - (n * (1 - 0.15 * j) + 28) * (0.12 + 0.88 * valley)
      c.lineTo(u, v)
    }
    c.lineTo(w + 2, horizon + 28)
    c.closePath()
    c.fillStyle = [p[3], p[6], p[7], p[7], p[8]][j]
    c.globalAlpha = 0.45 + j * 0.11
    c.fill()
  }
  c.globalAlpha = 1
  const water = c.createLinearGradient(0, horizon, 0, h)
  water.addColorStop(0, p[3])
  water.addColorStop(0.22, p[7])
  water.addColorStop(0.82, p[8])
  water.addColorStop(1, p[9])
  c.fillStyle = water
  c.fillRect(0, horizon, w, h - horizon)
  c.save()
  c.rect(0, horizon, w, h)
  c.clip()
  c.globalCompositeOperation = 'screen'
  bloom(c, x, horizon, 230, p[4], 0.35)
  c.restore()
  for (let i = 0; i < 5100; i++) {
    const u = rand() * w,
      v = rand()
    c.fillStyle = rand() > 0.5 ? p[4] : p[9]
    c.globalAlpha = 0.02 + rand() * 0.12
    c.fillRect(u, horizon + v * 330, rand() * 45 + 1, 0.36 + rand() * 0.95)
  }
  c.fillStyle = p[5]
  for (let i = 0; i < 700; i++) {
    const t = rand() ** 1.6,
      dx = (rand() + rand() - 1) * (55 + 190 * t)
    c.globalAlpha = rand() * (1 - t) * Math.max(0.08, 0.97 - Math.abs(dx) / 92)
    c.fillRect(x + dx - rand() * 12, horizon + t * 260, rand() * 28, 0.3 + rand() * 1.78)
  }
  c.globalAlpha = 1
  // Headlands, remote lights and near-field pine silhouettes.
  for (let i = 0; i < 55; i++) {
    const u = rand() * w
    if (Math.abs(x - u) < 95) continue
    const v = horizon - 4 - rand() * 8
    c.fillStyle = p[5]
    circle(c, u, v, rand() * 1.2 + 0.4)
    bloom(c, u, v, 7, p[4], 0.32)
  }
  const ridge = (u: number) =>
    765 -
    147 * Math.exp(-(((u - w * 0.915) / 153) ** 2)) -
    100 * Math.exp(-(((u - w) / 100) ** 2)) +
    noise(u * 0.034) * 9
  observatory(c, 0.904 * w, ridge(0.904 * w) + 1, Math.min(1, w / 1680), p)
  c.fillStyle = p[9]
  c.beginPath()
  c.moveTo(w * 0.757, ridge(w * 0.757) + 4)
  for (let u = w * 0.755; u <= w + 2; u += 1.5) c.lineTo(u, ridge(u) + rand() * 5)
  c.lineTo(w, h)
  c.lineTo(w * 0.61, h)
  c.closePath()
  c.fill()
  for (let i = 0; i < 330; i++) {
    const u = w * (0.804 + rand() * 0.205)
    const size =
      (15 + rand() * 115) * Math.max(0, Math.min(1, Math.abs(0.907 * w - u) / 140 - 0.46))
    pine(c, u, ridge(u) + 9, size, rand)
  }
  for (let i = 0; i < 770; i++) {
    const u = rand() * w * 0.52
    const v = horizon + 114 + u * 0.18 + noise(u * 0.009) * 40
    const size = (1 - u / (w * 0.52)) * (rand() * 105 + 70)
    c.fillRect(u, v - 6, 5, h - v + 10)
    pine(c, u, v, size, rand)
  }
  for (let i = 0; i < 240; i++) {
    const u = rand() * w * 0.12
    pine(c, u, 805, (1 - u / (w * 0.13)) * (rand() * 210 + 140), rand)
  }
  const shade = c.createLinearGradient(0, 0, w, 0)
  shade.addColorStop(0, '#050a18cb')
  shade.addColorStop(0.37, '#080e20a0')
  shade.addColorStop(0.66, '#0d101b06')
  shade.addColorStop(1, '#02041620')
  c.fillStyle = shade
  c.fillRect(0, 0, w, h)
  const base = c.createLinearGradient(0, 0, 0, h)
  base.addColorStop(0, '#060b1780')
  base.addColorStop(0.13, '#080b1500')
  base.addColorStop(0.63, '#060b1500')
  base.addColorStop(0.94, '#050917e0')
  base.addColorStop(1, '#050917')
  c.fillStyle = base
  c.fillRect(0, 0, w, h)
  return canvas
}
