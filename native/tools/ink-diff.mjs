// Like pixel-diff.mjs, but counts only "ink" pixels: those where either image differs from its
// background colour (taken from the top-left pixel). Background pixels flatter a whole-image score.
// Usage: node native/tools/ink-diff.mjs reference.png candidate.png
import sharp from 'sharp'

const [reference, candidate] = process.argv.slice(2)
const load = (path) =>
  sharp(path).ensureAlpha().raw().toBuffer({ resolveWithObject: true })
const [a, b] = await Promise.all([load(reference), load(candidate)])
const { width, height } = a.info
const bg = (d) => [d[0], d[1], d[2]]
const [ba, bb] = [bg(a.data), bg(b.data)]
let ink = 0
const buckets = [0, 0, 0, 0, 0] // identical, <=3, <=8, <=32, >32
for (let i = 0; i < width * height; i++) {
  const o = i * 4
  const isInk = (d, bgc) =>
    d[o] !== bgc[0] || d[o + 1] !== bgc[1] || d[o + 2] !== bgc[2]
  if (!isInk(a.data, ba) && !isInk(b.data, bb)) continue
  ink++
  let worst = 0
  for (let c = 0; c < 3; c++)
    worst = Math.max(worst, Math.abs(a.data[o + c] - b.data[o + c]))
  buckets[
    worst === 0 ? 0 : worst <= 3 ? 1 : worst <= 8 ? 2 : worst <= 32 ? 3 : 4
  ]++
}
const pct = (n) => `${((100 * n) / ink).toFixed(1)}%`
let acc = 0
const cum = buckets.map((n) => (acc += n))
console.log(
  JSON.stringify({
    inkPixels: ink,
    identical: pct(cum[0]),
    within3: pct(cum[1]),
    within8: pct(cum[2]),
    within32: pct(cum[3]),
    over32: pct(buckets[4]),
  }),
)
