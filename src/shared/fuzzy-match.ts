import { foldSearchText } from './search-fold.ts'

export type FuzzySpan = readonly [start: number, end: number]

export type FuzzyTarget = {
  readonly path: string
  readonly foldedPath: string
  readonly foldedName: string
  readonly nameStart: number
  readonly isOpenTab?: boolean | undefined
  readonly recencyRank?: number | undefined
}

export type FuzzyMatchResult = {
  readonly score: number
  readonly spans: readonly FuzzySpan[]
  readonly nameSpans: readonly FuzzySpan[]
}

const NEG_INF = -1_000_000_000
const GAP_PENALTY = 2
const CONSECUTIVE_BONUS = 70
const MAX_DP_QUERY = 64
const MAX_DP_PATH = 512

export function prepareFuzzyTarget(
  path: string,
  options?: { isOpenTab?: boolean; recencyRank?: number },
): FuzzyTarget {
  const foldedPath = foldSearchText(path)
  const slash = foldedPath.lastIndexOf('/')
  const nameStart = slash + 1
  return {
    path,
    foldedPath,
    foldedName: foldedPath.slice(nameStart),
    nameStart,
    isOpenTab: options?.isOpenTab,
    recencyRank: options?.recencyRank,
  }
}

function isSubsequence(needle: string, haystack: string): boolean {
  let pos = 0
  for (let i = 0; i < needle.length; i++) {
    const ch = needle.charAt(i)
    const found = haystack.indexOf(ch, pos)
    if (found === -1) return false
    pos = found + 1
  }
  return true
}

function isBoundaryChar(ch: string): boolean {
  return ch === '/' || ch === '-' || ch === '_' || ch === ' ' || ch === '.'
}

function computeCharScores(target: FuzzyTarget): Int32Array {
  const { path, foldedPath, nameStart } = target
  const n = foldedPath.length
  const scores = new Int32Array(n)
  for (let j = 0; j < n; j++) {
    let score = j >= nameStart ? 25 : 5
    if (j === nameStart) {
      score += 120
    } else if (j === 0) {
      score += 90
    } else {
      const prev = foldedPath.charAt(j - 1)
      if (prev === '/') {
        score += 90
      } else if (isBoundaryChar(prev)) {
        score += 80
      } else {
        const orig = path.charAt(j)
        const origPrev = path.charAt(j - 1)
        if (orig >= 'A' && orig <= 'Z' && origPrev >= 'a' && origPrev <= 'z') {
          score += 60
        }
      }
    }
    scores[j] = score
  }
  return scores
}

function greedyFallback(
  token: string,
  target: FuzzyTarget,
  charScores: Int32Array,
): { score: number; indices: number[] } | null {
  const { foldedPath } = target
  const indices: number[] = []
  let pos = 0
  let score = 0
  for (let i = 0; i < token.length; i++) {
    const found = foldedPath.indexOf(token.charAt(i), pos)
    if (found === -1) return null
    const prevIdx = i > 0 ? indices[i - 1] : undefined
    if (prevIdx !== undefined) {
      if (found === prevIdx + 1) score += CONSECUTIVE_BONUS
      else score -= (found - prevIdx - 1) * GAP_PENALTY
    }
    score += charScores[found] ?? 0
    indices.push(found)
    pos = found + 1
  }
  return { score, indices }
}

function matchSingleToken(
  token: string,
  target: FuzzyTarget,
  charScores: Int32Array,
): { score: number; indices: number[] } | null {
  const { foldedPath } = target
  const m = token.length
  const n = foldedPath.length
  if (m === 0) return { score: 0, indices: [] }
  if (m > n || !isSubsequence(token, foldedPath)) return null
  if (m > MAX_DP_QUERY || n > MAX_DP_PATH) {
    return greedyFallback(token, target, charScores)
  }

  let prevRow = new Int32Array(n).fill(NEG_INF)
  let currRow = new Int32Array(n).fill(NEG_INF)
  const back = new Int16Array(m * n).fill(-1)

  const firstChar = token.charAt(0)
  for (let j = 0; j < n; j++) {
    if (foldedPath.charAt(j) === firstChar) {
      prevRow[j] = charScores[j] ?? 0
    }
  }

  for (let i = 1; i < m; i++) {
    currRow.fill(NEG_INF)
    const ch = token.charAt(i)
    let runningMax = NEG_INF
    let runningIdx = -1
    const rowOffset = i * n

    for (let j = 0; j < n; j++) {
      const prevAtJ = prevRow[j] ?? NEG_INF
      if (foldedPath.charAt(j) === ch) {
        const charScore = charScores[j] ?? 0
        let best = NEG_INF
        let bestPrev = -1

        if (runningMax > NEG_INF) {
          best = runningMax - GAP_PENALTY * (j - 1) + charScore
          bestPrev = runningIdx
        }
        if (j > 0) {
          const prevLeft = prevRow[j - 1] ?? NEG_INF
          if (prevLeft > NEG_INF) {
            const consecScore = prevLeft + CONSECUTIVE_BONUS + charScore
            if (consecScore > best) {
              best = consecScore
              bestPrev = j - 1
            }
          }
        }
        currRow[j] = best
        back[rowOffset + j] = bestPrev
      }

      if (prevAtJ > NEG_INF) {
        const candidate = prevAtJ + GAP_PENALTY * j
        if (candidate > runningMax) {
          runningMax = candidate
          runningIdx = j
        }
      }
    }

    const tmp = prevRow
    prevRow = currRow
    currRow = tmp
  }

  let bestEnd = -1
  let bestScore = NEG_INF
  for (let j = 0; j < n; j++) {
    const score = prevRow[j] ?? NEG_INF
    if (score > bestScore) {
      bestScore = score
      bestEnd = j
    }
  }
  if (bestEnd === -1) return null

  const indices = new Array<number>(m)
  let cur = bestEnd
  for (let i = m - 1; i >= 0; i--) {
    indices[i] = cur
    if (i > 0) cur = back[i * n + cur] ?? -1
  }
  return { score: bestScore, indices }
}

function indicesToSpans(indices: readonly number[]): FuzzySpan[] {
  if (indices.length === 0) return []
  const sorted = [...indices].sort((a, b) => a - b)
  const first = sorted[0]
  if (first === undefined) return []
  const spans: FuzzySpan[] = []
  let start = first
  let end = first + 1
  for (let i = 1; i < sorted.length; i++) {
    const idx = sorted[i]
    if (idx === undefined || idx < end) continue
    if (idx === end) {
      end = idx + 1
    } else {
      spans.push([start, end])
      start = idx
      end = idx + 1
    }
  }
  spans.push([start, end])
  return spans
}

function sliceSpansForName(
  spans: readonly FuzzySpan[],
  nameStart: number,
): FuzzySpan[] {
  const result: FuzzySpan[] = []
  for (const [start, end] of spans) {
    if (end <= nameStart) continue
    result.push([Math.max(0, start - nameStart), end - nameStart])
  }
  return result
}

function targetPriorBoost(target: FuzzyTarget): number {
  let boost = 0
  if (target.isOpenTab) boost += 400
  if (target.recencyRank !== undefined) {
    boost += Math.max(0, 250 - target.recencyRank * 15)
  }
  return boost
}

export function fuzzyMatch(
  query: string,
  target: FuzzyTarget,
): FuzzyMatchResult | null {
  const foldedQuery = foldSearchText(query).trim()
  if (!foldedQuery) {
    return {
      score:
        targetPriorBoost(target) -
        target.foldedPath.length * 0.1 -
        target.foldedName.length * 0.2,
      spans: [],
      nameSpans: [],
    }
  }

  const tokens = foldedQuery.split(/\s+/)
  const charScores = computeCharScores(target)
  const allIndices: number[] = []
  let score = 0

  for (const token of tokens) {
    const matched = matchSingleToken(token, target, charScores)
    if (!matched) return null
    score += matched.score
    for (const idx of matched.indices) {
      allIndices.push(idx)
    }
  }

  const { foldedPath, foldedName, nameStart } = target
  if (foldedPath === foldedQuery) {
    score += 12000
  } else if (foldedName === foldedQuery) {
    score += 10000
  } else if (foldedName.startsWith(foldedQuery)) {
    score += 5000
  } else if (foldedPath.startsWith(foldedQuery)) {
    score += 3500
  }

  if (allIndices.length > 0 && allIndices.every((idx) => idx >= nameStart)) {
    score += 2000
  }

  score += targetPriorBoost(target)
  score -= foldedPath.length * 0.1 + foldedName.length * 0.2

  const spans = indicesToSpans(allIndices)
  const nameSpans = sliceSpansForName(spans, nameStart)
  return { score, spans, nameSpans }
}

export function rankFuzzyTargets<T extends FuzzyTarget>(
  query: string,
  targets: readonly T[],
  limit = 60,
): { target: T; match: FuzzyMatchResult }[] {
  const results: { target: T; match: FuzzyMatchResult }[] = []
  const empty = !foldSearchText(query).trim()
  for (const target of targets) {
    const match = fuzzyMatch(query, target)
    if (match) results.push({ target, match })
  }
  results.sort(
    (left, right) =>
      right.match.score - left.match.score ||
      left.target.foldedName.localeCompare(right.target.foldedName) ||
      left.target.path.localeCompare(right.target.path),
  )
  return empty && results.length <= limit ? results : results.slice(0, limit)
}
