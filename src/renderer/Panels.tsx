import { useApp } from './Session'
import { Sheet } from './components'
import { Preferences } from './Preferences'
import { Prompts } from './Prompts'
import { Chats, Find, Timeline, Actions, Quest, Queue } from './Library'
import { MediaPanel } from './MediaPanel'
import './panels.css'

export function Panels() {
  const { pane } = useApp()
  switch (pane) {
    case 'chats':
      return <Chats />
    case 'history':
      return <Timeline />
    case 'search':
      return <Find />
    case 'quest':
      return <Quest />
    case 'actions':
      return <Actions />
    case 'media':
      return <MediaPanel />
    case 'queue':
      return <Queue />
    case 'settings':
    case 'display':
    case 'voice':
      return <Preferences />
    case 'prompts':
      return <Prompts />
    case 'plugins':
      return (
        <Sheet title="Plugins">
          <p>No plugins installed.</p>
        </Sheet>
      )
    default:
      return null
  }
}
