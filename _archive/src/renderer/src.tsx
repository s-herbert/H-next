import { createRoot } from 'react-dom/client'
import '@fontsource-variable/dynapuff'
import '@fontsource-variable/manrope'
import '@fontsource-variable/newsreader'
import '@fontsource-variable/newsreader/wght-italic.css'
import '@fontsource-variable/shantell-sans'
import './style.css'
import { App } from './App'
import { Session } from './Session'
import { connectPlugins } from './plugins'
const root = createRoot(document.getElementById('root')!)
void connectPlugins()
  .then(() => window.presence.read())
  .then((initial) =>
    root.render(
      <Session initial={initial}>
        <App />
      </Session>,
    ),
  )
  .catch((error) =>
    root.render(<div className="failure">H-next could not open this profile. {String(error)}</div>),
  )
