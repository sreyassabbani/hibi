import { ChevronDown, ChevronRight, FileText, Search, X } from 'lucide-react'
import {
  type ReactNode,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { WorkspaceTarget } from '../../shared/foundation-contracts'
import { foldSearchText } from '../../shared/search-fold'
import type { WorkspaceState } from '../../shared/workspace'
import type { WorkspaceTextMatch } from '../../shared/workspace-query'
import { IconButton, Panel, PanelMessage, TextInput } from '../../ui/Controls'
import { composing } from '../../ui/composing'
import { Sidebar, type SidebarProps } from '../../ui/Sidebar'

const DEBOUNCE_MS = 60
const PAGE_LIMIT = 60

function renderMatchLine(text: string, foldedNeedle: string): ReactNode {
  if (!foldedNeedle) return text
  const folded = foldSearchText(text)
  const parts: ReactNode[] = []
  let cursor = 0
  let index = folded.indexOf(foldedNeedle)
  while (index !== -1) {
    if (index > cursor) parts.push(text.slice(cursor, index))
    const end = index + foldedNeedle.length
    parts.push(
      <mark key={index} className="workspace-search-hit">
        {text.slice(index, end)}
      </mark>,
    )
    cursor = end
    index = folded.indexOf(foldedNeedle, cursor)
  }
  if (!parts.length) return text
  if (cursor < text.length) parts.push(text.slice(cursor))
  return parts
}

function splitPath(path: string): { name: string; dir: string } {
  const slash = path.lastIndexOf('/')
  return slash === -1
    ? { name: path, dir: '' }
    : { name: path.slice(slash + 1), dir: path.slice(0, slash) }
}

type FlatMatchItem = {
  readonly path: string
  readonly line: number
}

export function WorkspaceSearch({
  open,
  workspace,
  revision,
  overlay,
  onDismiss,
  resize,
  side = 'left',
  onSelectMatch,
  focusRequest,
}: {
  open: boolean
  workspace: WorkspaceState | null
  revision: number | undefined
  overlay: boolean
  onDismiss: () => void
  resize: NonNullable<SidebarProps['resize']>
  side?: 'left' | 'right'
  onSelectMatch: (path: string, line: number) => void
  focusRequest?: number
}) {
  const [query, setQuery] = useState('')
  const [submittedTick, setSubmittedTick] = useState(0)
  const [matches, setMatches] = useState<WorkspaceTextMatch[]>([])
  const [searching, setSearching] = useState(false)
  const [complete, setComplete] = useState(true)
  const [capReached, setCapReached] = useState(false)
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(
    () => new Set(),
  )
  const [activeIndex, setActiveIndex] = useState(-1)

  const inputRef = useRef<HTMLInputElement>(null)
  const searchId = useId()
  const activeTargetRef = useRef<WorkspaceTarget | null>(null)
  const immediateRef = useRef(false)

  const workspaceId = workspace?.id

  useEffect(() => {
    void focusRequest
    if (!open) return
    const timer = requestAnimationFrame(() => {
      const element = inputRef.current
      if (!element) return
      element.focus()
      element.select()
    })
    return () => cancelAnimationFrame(timer)
  }, [open, focusRequest])

  const cancelCurrent = useCallback(
    (lastQuery: string) => {
      const target = activeTargetRef.current
      if (!target || !lastQuery.trim()) return
      void window.hibi
        .queryWorkspaceReferences({
          target,
          kind: 'search-text',
          query: lastQuery,
          searchId,
          cancel: true,
        })
        .catch(() => {})
    },
    [searchId],
  )

  useEffect(() => {
    void revision
    void submittedTick
    const trimmed = query.trim()
    if (!open || !workspaceId || !trimmed) {
      setMatches([])
      setSearching(false)
      setComplete(true)
      setCapReached(false)
      setActiveIndex(-1)
      return
    }

    let cancelled = false
    const delay = immediateRef.current ? 0 : DEBOUNCE_MS
    immediateRef.current = false

    setSearching(true)
    setComplete(true)
    setCapReached(false)

    const timer = setTimeout(() => {
      const run = async () => {
        try {
          const header = await window.hibi.getWorkspaceHeader()
          if (
            cancelled ||
            !header?.target ||
            header.target.workspaceId !== workspaceId
          ) {
            if (!cancelled) setSearching(false)
            return
          }
          const target = header.target
          activeTargetRef.current = target

          const collected = new Map<string, WorkspaceTextMatch>()
          let cursor: string | undefined
          let allComplete = true
          let anyCapReached = false

          while (!cancelled) {
            const response = await window.hibi.queryWorkspaceReferences({
              target,
              kind: 'search-text',
              query: trimmed,
              ...(cursor !== undefined ? { cursor } : {}),
              limit: PAGE_LIMIT,
              searchId,
            })
            if (cancelled) return
            if (!response.ok || response.value.kind !== 'search-text') {
              setComplete(false)
              setSearching(false)
              return
            }

            allComplete &&= response.value.complete
            anyCapReached ||= response.value.capReached

            const pageMatches = response.value.matches ?? []
            if (pageMatches.length > 0) {
              for (const match of pageMatches) {
                collected.set(match.path, match)
              }
              setMatches([...collected.values()])
            }

            if (!response.value.hasMore || !response.value.nextCursor) break
            cursor = response.value.nextCursor
          }

          if (!cancelled) {
            setMatches([...collected.values()])
            setComplete(allComplete)
            setCapReached(anyCapReached)
            setSearching(false)
          }
        } catch {
          if (!cancelled) {
            setComplete(false)
            setSearching(false)
          }
        }
      }
      void run()
    }, delay)

    return () => {
      cancelled = true
      clearTimeout(timer)
      cancelCurrent(trimmed)
    }
  }, [
    open,
    workspaceId,
    query,
    revision,
    submittedTick,
    searchId,
    cancelCurrent,
  ])

  const foldedNeedle = useMemo(() => foldSearchText(query.trim()), [query])

  const flatItems = useMemo<FlatMatchItem[]>(() => {
    const items: FlatMatchItem[] = []
    for (const file of matches) {
      if (collapsed.has(file.path)) continue
      for (const hit of file.lines) {
        items.push({ path: file.path, line: hit.line })
      }
    }
    return items
  }, [matches, collapsed])

  const totalHits = useMemo(
    () => matches.reduce((sum, file) => sum + file.lines.length, 0),
    [matches],
  )

  const toggleCollapsed = useCallback((path: string) => {
    setCollapsed((current) => {
      const next = new Set(current)
      if (next.has(path)) next.delete(path)
      else next.add(path)
      return next
    })
  }, [])

  const moveSelection = useCallback(
    (delta: number) => {
      if (!flatItems.length) return
      setActiveIndex((current) => {
        if (current < 0) return delta > 0 ? 0 : flatItems.length - 1
        return (current + delta + flatItems.length) % flatItems.length
      })
    },
    [flatItems.length],
  )

  const trimmedQuery = query.trim()

  let statusText = ''
  if (trimmedQuery && workspaceId) {
    if (searching && matches.length === 0) {
      statusText = 'Searching…'
    } else {
      const matchLabel = totalHits === 1 ? '1 match' : `${totalHits} matches`
      const fileLabel =
        matches.length === 1 ? '1 file' : `${matches.length} files`
      statusText = `${matchLabel} in ${fileLabel}`
      if (searching) statusText += ' · Searching…'
      else if (capReached || !complete) statusText += ' · Incomplete'
    }
  }

  let flatCursor = 0

  const content = (
    <Panel className="workspace-search">
      <search
        className="workspace-search-body"
        aria-label="Search workspace"
        onKeyDown={(event) => {
          if (composing(event)) return
          if (event.key === 'ArrowDown') {
            event.preventDefault()
            moveSelection(1)
          } else if (event.key === 'ArrowUp') {
            event.preventDefault()
            moveSelection(-1)
          } else if (event.key === 'Enter' && activeIndex >= 0) {
            const item = flatItems[activeIndex]
            if (item) {
              event.preventDefault()
              onSelectMatch(item.path, item.line)
            }
          }
        }}
      >
        <div className="workspace-search-bar">
          <TextInput
            ref={inputRef}
            aria-label="Search workspace"
            placeholder="Search in workspace…"
            autoComplete="off"
            spellCheck={false}
            value={query}
            onChange={(event) => {
              setQuery(event.target.value)
              setActiveIndex(-1)
            }}
            onKeyDown={(event) => {
              if (composing(event)) return
              if (event.key === 'Enter' && activeIndex < 0) {
                event.preventDefault()
                immediateRef.current = true
                setSubmittedTick((tick) => tick + 1)
              } else if (event.key === 'Escape' && query) {
                event.preventDefault()
                event.stopPropagation()
                setQuery('')
                setActiveIndex(-1)
              }
            }}
          />
          {query && (
            <IconButton
              type="button"
              aria-label="Clear search"
              title="Clear search"
              onClick={() => {
                setQuery('')
                setActiveIndex(-1)
                inputRef.current?.focus()
              }}
            >
              <X size={14} aria-hidden="true" />
            </IconButton>
          )}
        </div>

        {!workspaceId ? (
          <PanelMessage icon={<Search size={24} />} title="No workspace open">
            Open a workspace folder to search its notes.
          </PanelMessage>
        ) : !trimmedQuery ? (
          <PanelMessage icon={<Search size={24} />} title="Search workspace">
            Type to find text across all notes.
          </PanelMessage>
        ) : !searching && matches.length === 0 ? (
          <PanelMessage icon={<Search size={24} />} title="No matches found">
            Try a different search term.
          </PanelMessage>
        ) : (
          <section
            className="workspace-search-results"
            aria-label="Search results"
            aria-busy={searching || undefined}
          >
            {matches.map((file) => {
              const isCollapsed = collapsed.has(file.path)
              const { name, dir } = splitPath(file.path)
              return (
                <div key={file.path} className="workspace-search-group">
                  <button
                    type="button"
                    className="workspace-search-file"
                    aria-expanded={!isCollapsed}
                    title={file.path}
                    onClick={() => toggleCollapsed(file.path)}
                  >
                    {isCollapsed ? (
                      <ChevronRight size={14} aria-hidden="true" />
                    ) : (
                      <ChevronDown size={14} aria-hidden="true" />
                    )}
                    <FileText
                      size={14}
                      className="workspace-search-file-icon"
                      aria-hidden="true"
                    />
                    <span className="workspace-search-file-label">
                      <span>{name}</span>
                      {dir && (
                        <span className="workspace-search-file-dir">{dir}</span>
                      )}
                    </span>
                    <span className="workspace-search-file-count">
                      {file.lines.length}
                    </span>
                  </button>
                  {!isCollapsed &&
                    file.lines.map((hit) => {
                      const itemIndex = flatCursor++
                      const selected = itemIndex === activeIndex
                      return (
                        <button
                          key={`${file.path}:${hit.line}`}
                          type="button"
                          className="workspace-search-match"
                          data-selected={selected || undefined}
                          onClick={() => {
                            setActiveIndex(itemIndex)
                            onSelectMatch(file.path, hit.line)
                          }}
                        >
                          <span className="workspace-search-line">
                            {hit.line}
                          </span>
                          <span className="workspace-search-snippet">
                            {renderMatchLine(hit.text, foldedNeedle)}
                          </span>
                        </button>
                      )
                    })}
                </div>
              )
            })}
          </section>
        )}
      </search>
    </Panel>
  )

  return (
    <Sidebar
      className="document-sidebar workspace-search-sidebar"
      side={side}
      label="Search"
      header={side === 'left' ? <span>Search</span> : null}
      footer={
        statusText ? (
          <span role="status" aria-live="polite">
            {statusText}
          </span>
        ) : null
      }
      items={[]}
      selected={null}
      onSelect={() => {}}
      content={content}
      open={open}
      overlay={overlay}
      onDismiss={onDismiss}
      resize={resize}
      collapsible={false}
    />
  )
}
