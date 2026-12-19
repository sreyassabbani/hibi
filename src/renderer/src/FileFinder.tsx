import { FileText } from 'lucide-react'
import {
  type CSSProperties,
  memo,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import {
  type FuzzySpan,
  type FuzzyTarget,
  rankFuzzyTargets,
} from '../../shared/fuzzy-match'
import { foldSearchText } from '../../shared/search-fold'
import type { WorkspaceEntry } from '../../shared/workspace'
import { composing } from '../../ui/composing'
import { ShortcutKeys } from '../../ui/ShortcutKeys'
import { PaletteFrame, type PaletteFrameParts } from './PaletteFrame'

const MAX_FILE_RESULTS = 60

export type FileFinderTab = {
  readonly id?: string
  readonly name: string
  readonly path?: string
  readonly dirty?: boolean
}

type IndexedFile = FuzzyTarget & {
  readonly name: string
  readonly dir: string
  readonly dirty?: boolean | undefined
}

type FileFinderProps = {
  entries: readonly WorkspaceEntry[]
  tabs?: readonly FileFinderTab[]
  activePath?: string | null
  recentPaths?: readonly string[]
  platform: string
  onClose: () => void
  onOpen: (path: string) => void
  onOpenRight?: (path: string) => void
}

const matchStyle: CSSProperties = {
  background: 'transparent',
  color: 'var(--accent)',
  fontWeight: 600,
}

function renderHighlighted(
  text: string,
  spans: readonly FuzzySpan[],
): ReactNode {
  if (!spans.length) return text
  const parts: ReactNode[] = []
  let cursor = 0
  for (const [start, end] of spans) {
    if (start > cursor) parts.push(text.slice(cursor, start))
    parts.push(
      <mark key={start} className="file-finder-match" style={matchStyle}>
        {text.slice(start, end)}
      </mark>,
    )
    cursor = end
  }
  if (cursor < text.length) parts.push(text.slice(cursor))
  return parts
}

function flattenEntries(
  entries: readonly WorkspaceEntry[],
  openPaths: ReadonlySet<string>,
  openNames: ReadonlySet<string>,
  recentRanks: ReadonlyMap<string, number>,
): IndexedFile[] {
  const files: IndexedFile[] = []
  const stack: WorkspaceEntry[] = []
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i]
    if (entry) stack.push(entry)
  }
  while (stack.length > 0) {
    const entry = stack.pop()
    if (!entry) continue
    if (entry.kind === 'folder') {
      const children = entry.children
      if (children) {
        for (let i = children.length - 1; i >= 0; i--) {
          const child = children[i]
          if (child) stack.push(child)
        }
      }
      continue
    }
    const foldedPath = foldSearchText(entry.path)
    const slash = foldedPath.lastIndexOf('/')
    const nameStart = slash + 1
    files.push({
      path: entry.path,
      name: entry.name,
      dir: slash > 0 ? entry.path.slice(0, slash) : '',
      foldedPath,
      foldedName: foldedPath.slice(nameStart),
      nameStart,
      isOpenTab: openPaths.has(entry.path) || openNames.has(entry.name),
      recencyRank: recentRanks.get(entry.path),
      dirty: entry.dirty,
    })
  }
  return files
}

function dirSpans(spans: readonly FuzzySpan[], dirLength: number): FuzzySpan[] {
  if (!dirLength || !spans.length) return []
  const result: FuzzySpan[] = []
  for (const [start, end] of spans) {
    if (start >= dirLength) break
    result.push([start, Math.min(end, dirLength)])
  }
  return result
}

const FileRow = memo(function FileRow({
  file,
  spans,
  nameSpans,
  index,
  selected,
  onHover,
  onOpen,
}: {
  file: IndexedFile
  spans: readonly FuzzySpan[]
  nameSpans: readonly FuzzySpan[]
  index: number
  selected: boolean
  onHover: (index: number) => void
  onOpen: (path: string, splitRight: boolean) => void
}) {
  const pathSpans = useMemo(
    () => dirSpans(spans, file.dir.length),
    [spans, file.dir.length],
  )
  return (
    <div
      id={`file-finder-item-${index}`}
      role="option"
      aria-selected={selected}
      tabIndex={-1}
      onMouseMove={() => onHover(index)}
      onMouseDown={(event) => event.preventDefault()}
      onClick={(event) => onOpen(file.path, event.metaKey || event.ctrlKey)}
      onKeyDown={(event) => {
        if (event.key === 'Enter') {
          onOpen(file.path, event.metaKey || event.ctrlKey)
        }
      }}
    >
      <FileText
        size={16}
        strokeWidth={1.5}
        className="command-icon"
        aria-hidden="true"
      />
      <span className="command-copy">
        <span className="command-label">
          {renderHighlighted(file.name, nameSpans)}
        </span>
        {file.dir && (
          <span className="command-detail" title={file.path}>
            {renderHighlighted(file.dir, pathSpans)}
          </span>
        )}
      </span>
      {file.isOpenTab && <span className="command-category">Open</span>}
    </div>
  )
})

export function FileFinder(props: FileFinderProps) {
  return (
    <PaletteFrame
      label="Quick open"
      searchLabel="Search files"
      placeholder="Open file…"
      closeLabel="Close quick open"
      onClose={props.onClose}
    >
      {(frame) => <FileFinderBody frame={frame} {...props} />}
    </PaletteFrame>
  )
}

function FileFinderBody({
  frame,
  entries,
  tabs,
  activePath,
  recentPaths,
  platform,
  onClose,
  onOpen,
  onOpenRight,
}: FileFinderProps & { frame: PaletteFrameParts }) {
  const { dialog, query, setActive } = frame
  const closing = useRef(false)
  const closeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  )
  const [selected, setSelected] = useState(0)
  const list = useRef<HTMLDivElement>(null)
  const [marker, setMarker] = useState<{ top: number; height: number } | null>(
    null,
  )

  const indexed = useMemo(() => {
    const openPaths = new Set<string>()
    const openNames = new Set<string>()
    if (activePath) openPaths.add(activePath)
    if (tabs) {
      for (const tab of tabs) {
        if (tab.path) openPaths.add(tab.path)
        else if (tab.name) openNames.add(tab.name)
      }
    }
    const recentRanks = new Map<string, number>()
    if (recentPaths) {
      recentPaths.forEach((path, index) => {
        recentRanks.set(path, index)
      })
    }
    return flattenEntries(entries, openPaths, openNames, recentRanks)
  }, [entries, tabs, activePath, recentPaths])

  const results = useMemo(
    () => rankFuzzyTargets(query, indexed, MAX_FILE_RESULTS),
    [query, indexed],
  )

  const active = results.length ? Math.min(selected, results.length - 1) : -1
  const activeId = active >= 0 ? `file-finder-item-${active}` : undefined
  const resultCount = results.length

  useLayoutEffect(() => {
    setActive(activeId)
  }, [activeId, setActive])

  // biome-ignore lint/correctness/useExhaustiveDependencies: selection and filtering change the measured row.
  useLayoutEffect(() => {
    const container = list.current
    const row = container?.querySelector<HTMLElement>('[aria-selected="true"]')
    if (!container || !row) {
      setMarker(null)
      return
    }
    const measure = () =>
      setMarker((current) => {
        const next = { top: row.offsetTop, height: row.offsetHeight }
        return current?.top === next.top && current.height === next.height
          ? current
          : next
      })
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(container)
    observer.observe(row)
    return () => observer.disconnect()
  }, [activeId, resultCount])

  useEffect(() => () => clearTimeout(closeTimer.current), [])

  useEffect(() => {
    if (activeId) {
      window.document
        .getElementById(activeId)
        ?.scrollIntoView({ block: 'nearest' })
    }
  }, [activeId])

  const close = useCallback(
    (after?: () => void) => {
      if (closing.current) return
      closing.current = true
      const finish = () => {
        dialog.current?.close()
        onClose()
        if (after) setTimeout(after, 0)
      }
      if (matchMedia('(prefers-reduced-motion: reduce)').matches) finish()
      else {
        dialog.current?.classList.add('closing')
        closeTimer.current = setTimeout(finish, 140)
      }
    },
    [dialog, onClose],
  )

  const openFile = useCallback(
    (path: string, splitRight: boolean) => {
      close(() => {
        if (splitRight && onOpenRight) onOpenRight(path)
        else onOpen(path)
      })
    },
    [close, onOpen, onOpenRight],
  )

  useEffect(() => {
    if (!frame.enter.current || closing.current) return
    frame.enter.current = false
    const first = results[0]
    if (first) openFile(first.target.path, false)
  }, [frame.enter, results, openFile])

  frame.behaviour.current = {
    close,
    onChange() {
      setSelected(0)
    },
    onDialogKeyDown(event) {
      if (event.key === 'Escape' && !composing(event)) {
        event.preventDefault()
        close()
      }
    },
    onKeyDown(event) {
      if (composing(event)) return
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault()
        if (results.length) {
          setSelected(
            (active + (event.key === 'ArrowDown' ? 1 : results.length - 1)) %
              results.length,
          )
        }
      } else if (event.key === 'Home') {
        event.preventDefault()
        if (results.length) setSelected(0)
      } else if (event.key === 'End') {
        event.preventDefault()
        if (results.length) setSelected(results.length - 1)
      } else if (event.key === 'Enter') {
        event.preventDefault()
        const picked = results[active]
        if (picked) {
          openFile(picked.target.path, event.metaKey || event.ctrlKey)
        }
      }
    },
  }

  return (
    <>
      <div
        id="command-results"
        ref={list}
        className="command-results"
        role="listbox"
        aria-label="Files"
      >
        {marker && (
          <div
            className="command-selection"
            aria-hidden="true"
            style={{
              transform: `translateY(${marker.top}px)`,
              height: marker.height,
            }}
          />
        )}
        {results.map((item, index) => (
          <FileRow
            key={item.target.path}
            file={item.target}
            spans={item.match.spans}
            nameSpans={item.match.nameSpans}
            index={index}
            selected={index === active}
            onHover={setSelected}
            onOpen={openFile}
          />
        ))}
      </div>
      {results.length === 0 && (
        <p className="commands-empty" role="status">
          {indexed.length === 0
            ? 'Open a workspace to search files.'
            : 'No files found.'}
        </p>
      )}
      <footer className="palette-footer">
        <span>
          <ShortcutKeys shortcut="arrowup" platform={platform} />
          <ShortcutKeys shortcut="arrowdown" platform={platform} /> Navigate
        </span>
        <span>
          <ShortcutKeys shortcut="enter" platform={platform} /> Open
        </span>
        {onOpenRight && (
          <span>
            <ShortcutKeys shortcut="mod+enter" platform={platform} /> Open right
          </span>
        )}
        <span className="palette-escape">
          <ShortcutKeys shortcut="escape" platform={platform} /> Close
        </span>
      </footer>
    </>
  )
}
