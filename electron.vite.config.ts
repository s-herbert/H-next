import { defineConfig } from 'electron-vite'
import react from '@vitejs/plugin-react'
import { resolve } from 'node:path'

export default defineConfig(({ mode }) => {
  const verification = mode === 'verification'
  const destination = verification ? '.verification' : 'out'
  const define = { __VERIFY__: JSON.stringify(verification) }
  return {
    main: {
      define,
      build: {
        outDir: destination + '/main',
        rollupOptions: {
          external: ['node:sqlite'],
          input: {
            index: resolve('src/main/index.ts'),
            'plugin-host': resolve('src/main/plugins/host.ts'),
          },
        },
      },
    },
    preload: {
      define,
      build: {
        outDir: destination + '/preload',
        rollupOptions: { output: { format: 'cjs', entryFileNames: '[name].cjs' } },
      },
    },
    renderer: { define, plugins: [react()], build: { outDir: destination + '/renderer' } },
  }
})
