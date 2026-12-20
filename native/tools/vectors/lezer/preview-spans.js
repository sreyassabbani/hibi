// From the repository root, regenerate with
// node_modules/.bin/esbuild native/tools/vectors/lezer/preview-spans.js --bundle --minify --outfile=native/crates/hibi-lezer-md/src/preview.js
import { TreeFragment } from '@lezer/common'
import { GFM, parser } from '@lezer/markdown'
import { obsidianSyntax } from '../../../../src/addons/markdown/formatted-syntax'
import {
  blockMathSyntax,
  inlineMathSyntax,
} from '../../../../src/addons/math/formatted-syntax'

const markdown = parser.configure([
  GFM,
  obsidianSyntax,
  inlineMathSyntax,
  blockMathSyntax,
])

// The kinds arrive as indexes into this list, so a note's thousands of nodes cross into Rust as
// numbers instead of strings.
globalThis.previewKinds = () => markdown.nodeSet.types.map((type) => type.name)

function spans(tree) {
  const out = []
  tree.iterate({
    enter({ type, from, to }) {
      out.push(type.id, from, to)
    },
  })
  return out
}

globalThis.previewSpans = (source) => spans(markdown.parse(source))

// The note being edited. Lezer reuses the parts of its last tree that an edit left alone.
let fragments = []

/** Parses `source`, which differs from the last one only between these UTF-16 offsets. */
globalThis.previewEdit = (source, fromA, toA, toB) => {
  const kept = TreeFragment.applyChanges(fragments, [
    { fromA, toA, fromB: fromA, toB },
  ])
  const tree = markdown.parse(source, kept)
  fragments = TreeFragment.addTree(tree, kept)
  return spans(tree)
}
