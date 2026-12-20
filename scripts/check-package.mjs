process.env.HN_PACKAGED = '1'
if (process.argv.length === 2) process.argv.push('plugins')
await import('./electron.mjs')
