export type TabKind = 'document' | 'blank' | 'addon'

export type TabStripEntry = {
  id: string
  kind: TabKind
}

export type BlankTabsState = {
  tabs: readonly string[]
  activeId: string | null
  /** Document or addon tab to restore if the active blank tab closes. */
  returnTabId: string | null
}

export type BlankTabCloseResult = {
  closed: boolean
  wasActive: boolean
  nextActiveBlankId: string | null
  returnTabId: string | null
}

export type CloseTabTarget =
  | { kind: 'addon'; id: string }
  | { kind: 'blank'; id: string }
  | { kind: 'document'; id: string }
  | null

export function buildTabStrip({
  documentTabs,
  blankTabs,
  addonTabs,
}: {
  documentTabs: readonly { id: string }[]
  blankTabs: readonly string[]
  addonTabs: readonly { id: string }[]
}): TabStripEntry[] {
  return [
    ...documentTabs.map((tab) => ({ id: tab.id, kind: 'document' as const })),
    ...blankTabs.map((id) => ({ id, kind: 'blank' as const })),
    ...addonTabs.map((tab) => ({ id: tab.id, kind: 'addon' as const })),
  ]
}

export function resolveActiveTabId({
  activeAddonTabId,
  activeBlankTabId,
  documentTabId,
  blankTabs,
}: {
  activeAddonTabId: string | null | undefined
  activeBlankTabId: string | null | undefined
  documentTabId: string | null | undefined
  blankTabs: readonly string[]
}): string | null {
  if (activeAddonTabId) return activeAddonTabId
  if (activeBlankTabId && blankTabs.includes(activeBlankTabId))
    return activeBlankTabId
  return documentTabId ?? null
}

export function nextCycledTab(
  strip: readonly TabStripEntry[],
  activeId: string | null | undefined,
  step: 1 | -1,
): TabStripEntry | null {
  if (!activeId || strip.length < 2) return null
  const index = strip.findIndex((tab) => tab.id === activeId)
  if (index < 0) return null
  return strip[(index + step + strip.length) % strip.length] ?? null
}

export function resolveCloseTabTarget({
  activeAddonTabId,
  activeBlankTabId,
  documentTabId,
  openDocumentTabIds,
  blankTabs,
}: {
  activeAddonTabId: string | null | undefined
  activeBlankTabId: string | null | undefined
  documentTabId: string | null | undefined
  openDocumentTabIds: readonly string[]
  blankTabs: readonly string[]
}): CloseTabTarget {
  if (activeAddonTabId) return { kind: 'addon', id: activeAddonTabId }
  if (activeBlankTabId && blankTabs.includes(activeBlankTabId))
    return { kind: 'blank', id: activeBlankTabId }
  if (documentTabId && openDocumentTabIds.includes(documentTabId))
    return { kind: 'document', id: documentTabId }
  const trailingBlank = blankTabs.at(-1)
  if (trailingBlank) return { kind: 'blank', id: trailingBlank }
  return null
}

export function createBlankTabsStore() {
  let state: BlankTabsState = {
    tabs: [],
    activeId: null,
    returnTabId: null,
  }
  let counter = 0
  const listeners = new Set<() => void>()
  const emit = () => {
    for (const listener of listeners) listener()
  }

  return {
    subscribe(listener: () => void) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    snapshot(): BlankTabsState {
      return state
    },
    open(returnTabId: string | null = null): string {
      const id = `blank-tab-${++counter}`
      state = {
        tabs: [...state.tabs, id],
        activeId: id,
        returnTabId: state.activeId ? state.returnTabId : returnTabId,
      }
      emit()
      return id
    },
    select(id: string): boolean {
      if (!state.tabs.includes(id)) return false
      if (state.activeId === id) return true
      state = {
        ...state,
        activeId: id,
        returnTabId: null,
      }
      emit()
      return true
    },
    selectLast(): string | null {
      const last = state.tabs.at(-1) ?? null
      if (!last) return null
      if (state.activeId !== last) {
        state = {
          ...state,
          activeId: last,
          returnTabId: null,
        }
        emit()
      }
      return last
    },
    deactivate(): boolean {
      if (state.activeId === null && state.returnTabId === null) return false
      state = {
        ...state,
        activeId: null,
        returnTabId: null,
      }
      emit()
      return true
    },
    consumeActive(): string | null {
      const id = state.activeId
      if (!id) return null
      state = {
        tabs: state.tabs.filter((tab) => tab !== id),
        activeId: null,
        returnTabId: null,
      }
      emit()
      return id
    },
    consume(id: string | null | undefined): boolean {
      if (!id || !state.tabs.includes(id)) return false
      const wasActive = state.activeId === id
      state = {
        tabs: state.tabs.filter((tab) => tab !== id),
        activeId: wasActive ? null : state.activeId,
        returnTabId:
          wasActive || state.returnTabId === id ? null : state.returnTabId,
      }
      emit()
      return true
    },
    close(id: string): BlankTabCloseResult {
      const index = state.tabs.indexOf(id)
      if (index < 0)
        return {
          closed: false,
          wasActive: false,
          nextActiveBlankId: state.activeId,
          returnTabId: state.returnTabId,
        }
      const next = state.tabs.filter((tab) => tab !== id)
      const wasActive = state.activeId === id
      const nextActiveBlankId = wasActive
        ? (next[index] ?? next[index - 1] ?? null)
        : state.activeId
      const returnTabId =
        wasActive && nextActiveBlankId === null ? state.returnTabId : null
      state = {
        tabs: next,
        activeId: nextActiveBlankId,
        returnTabId: !wasActive
          ? state.returnTabId
          : nextActiveBlankId !== null
            ? state.returnTabId
            : null,
      }
      emit()
      return {
        closed: true,
        wasActive,
        nextActiveBlankId,
        returnTabId,
      }
    },
    reconcileOpenDocuments(
      openDocumentIds: readonly string[],
      openAddonIds: readonly string[],
      activeAddonId: string | null | undefined,
    ): void {
      let nextState = state
      if (
        nextState.returnTabId &&
        !openDocumentIds.includes(nextState.returnTabId) &&
        !openAddonIds.includes(nextState.returnTabId)
      ) {
        nextState = { ...nextState, returnTabId: null }
      }
      if (
        openDocumentIds.length === 0 &&
        !activeAddonId &&
        nextState.tabs.length > 0 &&
        nextState.activeId === null
      ) {
        nextState = {
          ...nextState,
          activeId: nextState.tabs.at(-1) ?? null,
          returnTabId: null,
        }
      }
      if (nextState !== state) {
        state = nextState
        emit()
      }
    },
  }
}
