import { FilePlus, FileSearch } from 'lucide-react'
import type { Hotkeys } from '../../shared/hotkeys'
import { Button } from '../../ui/Controls'
import { ShortcutKeys } from '../../ui/ShortcutKeys'

export function BlankTabPage({
  tabId,
  hotkeys,
  platform,
  onQuickOpen,
  onNewPage,
}: {
  tabId: string
  hotkeys: Hotkeys
  platform: string
  onQuickOpen: () => void
  onNewPage: () => void
}) {
  return (
    <section
      className="blank-tab-page"
      role="tabpanel"
      id="blank-tab-panel"
      aria-labelledby={`blank-tab-${tabId}`}
    >
      <div className="blank-tab-actions">
        <Button
          variant="row"
          className="blank-tab-action"
          onClick={onQuickOpen}
        >
          <span className="blank-tab-action-copy">
            <FileSearch size={16} strokeWidth={1.5} aria-hidden="true" />
            <span>Open a page</span>
          </span>
          {hotkeys['quick-open'] && (
            <ShortcutKeys
              shortcut={hotkeys['quick-open']}
              platform={platform}
            />
          )}
        </Button>
        <Button variant="row" className="blank-tab-action" onClick={onNewPage}>
          <span className="blank-tab-action-copy">
            <FilePlus size={16} strokeWidth={1.5} aria-hidden="true" />
            <span>Create a new page</span>
          </span>
          {hotkeys.new && (
            <ShortcutKeys shortcut={hotkeys.new} platform={platform} />
          )}
        </Button>
      </div>
    </section>
  )
}
