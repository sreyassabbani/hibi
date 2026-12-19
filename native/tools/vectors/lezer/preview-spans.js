// From the repository root, regenerate with
// node_modules/.bin/esbuild native/tools/vectors/lezer/preview-spans.js --bundle --minify --outfile=native/crates/hibi-lezer-md/src/preview.js
import { GFM, parser } from '@lezer/markdown'
import { obsidianSyntax } from '../../../../src/addons/markdown/formatted-syntax'

const markdown = parser.configure([GFM, obsidianSyntax])
globalThis.previewSpans = (source) => {
  const spans = []
  markdown.parse(source).iterate({
    enter({ name, from, to }) {
      spans.push([name, from, to])
    },
  })
  return spans
}
