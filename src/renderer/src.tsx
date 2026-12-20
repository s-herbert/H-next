import { createRoot } from 'react-dom/client'
import '@fontsource-variable/manrope'
import '@fontsource-variable/newsreader'
import '@fontsource-variable/shantell-sans'
void window.presence.read().then(({ name, visits }) =>
  createRoot(document.getElementById('root')!).render(
    <main data-visits={visits}>
      <h1>{name}</h1>
    </main>,
  ),
)
