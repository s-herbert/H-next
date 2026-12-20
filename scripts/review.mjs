import { basename, join, resolve } from 'node:path'
import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'

// Only the complete desktop suite publishes a gallery. Named reruns keep
// their own evidence and never mix images from different runs here.
export function writeReview(evidence) {
  const read = (dir, file) => JSON.parse(readFileSync(join(dir, file), 'utf8'))
  const dir = resolve('artifacts/review')
  mkdirSync(dir, { recursive: true })
  const runs = Object.fromEntries(
    Object.entries(evidence).map(([name, path]) => [
      name,
      {
        directory: basename(path),
        launches: readdirSync(path).filter((file) => file.endsWith('.result.json')).length,
      },
    ]),
  )
  const launches = Object.values(runs).reduce((n, r) => n + r.launches, 0)
  const hz = read(evidence.plugins, 'install.stereo.json')[0].channels.map((c) =>
    Number(c.hz.toFixed(2)),
  )
  const cycles = read(evidence.media, 'media.samples.json').map((s) => s.dom)
  const measured = { created: new Date().toISOString(), runs, launches, hz, cycles }
  writeFileSync(join(dir, 'measurements.json'), JSON.stringify(measured, null, 2) + '\n')
  const images = [
    ['startup', 'launch-1.cover', 'The observatory', 'First launch with a fresh profile.'],
    [
      'retry',
      'first.reply',
      'A reply in motion',
      'The first take stays available after retrying and reopening.',
    ],
    [
      'speech',
      'speak.speech',
      'Spoken words',
      'The WebGL highlight follows a timed, synthetic voice track.',
    ],
    [
      'paging',
      'pages.compact',
      'Compact reading',
      'A long Japanese response at the minimum window size.',
    ],
    ['story', 'story.prompts', 'Prompt editor', 'Review the assembled request for this story.'],
    ['story', 'story.history', 'History', 'A sidequest returns to the parent conversation.'],
    [
      'media',
      'media.playlist',
      'Audio playlist',
      'Local tracks with a live spectrum and independent transport.',
    ],
    [
      'media',
      'media.video',
      'Video playback',
      `The decoder released its source after all ${cycles.length} playback cycles.`,
    ],
    [
      'plugins',
      'install.tones',
      'Binaurals',
      `Measured ${hz[0]} Hz on the left and ${hz[1]} Hz on the right before muting.`,
    ],
    ['plugins', 'install.replay', 'Tool replay', 'A saved tool call can run again after playback.'],
  ].map(([name, file, title, detail]) => {
    const png = file + '.png'
    copyFileSync(join(evidence[name], png), join(dir, png))
    return `<figure><a href="${png}"><img src="${png}" alt="${title} in H-next"></a>
      <figcaption><strong>${title}</strong>${detail}</figcaption></figure>`
  })
  writeFileSync(
    join(dir, 'index.html'),
    `<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>H-next · Desktop review</title>
<style>
*{box-sizing:border-box}body{margin:0;background:radial-gradient(80% 450px at 20% 0,#212039,transparent),#0b0c15;color:#bbb9ce;font:15px/1.5 system-ui}
main{width:min(92%,1350px);margin:0 auto;padding:52px 0}
small,a{color:#feb696}small{text-transform:uppercase;letter-spacing:.17em;font-weight:600}
h1,strong{font:normal clamp(38px,6vw,70px)/1.1 Georgia,serif;color:#fff7e9}
h1{margin:14px 0 8px}p{margin:0 0 30px}
section{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,480px),1fr));gap:38px 26px}
figure{margin:0}figure a{display:block;border-radius:15px;cursor:zoom-in;border:1px solid #ffffff25;overflow:hidden}
figure a:hover,figure a:focus-visible{outline:2px solid #feb696}img{width:100%;height:auto;display:block}
strong{display:block;font-size:24px;margin:16px 0 6px}footer{border-top:1px solid #ffffff20;margin-top:40px;padding-top:18px}
</style>
<main><small>H-next &nbsp; / &nbsp; Desktop review</small><h1>The stage in use</h1>
<p>${Object.keys(runs).length} workflows passed across ${launches} hidden launches. All stories and media are fixtures. Select an image for full size.</p>
<section>${images.join('\n')}</section>
<footer>${measured.created.slice(0, 10)} &nbsp; · &nbsp; <a href="measurements.json">Run folders and measurements</a></footer></main></html>`,
  )
  console.log('Desktop review', join(dir, 'index.html'))
}
