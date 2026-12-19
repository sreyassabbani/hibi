// Compares two same-size PNGs (Electron reference vs Rune) pixel by pixel.
// Usage: node native/tools/pixel-diff.mjs reference.png candidate.png [heatmap.png]
// Prints the share of identical pixels and of pixels within 3, 8 and 32 of 255 on the worst channel,
// and writes a heatmap (black = identical, red = different, brighter = larger) when asked.
import sharp from 'sharp'

const [reference, candidate, heatmap] = process.argv.slice(2)
if (!reference || !candidate) {
  console.error(
    'usage: pixel-diff.mjs reference.png candidate.png [heatmap.png]',
  )
  process.exit(2)
}
const load = (path) =>
  sharp(path).ensureAlpha().raw().toBuffer({ resolveWithObject: true })
const [a, b] = await Promise.all([load(reference), load(candidate)])
if (a.info.width !== b.info.width || a.info.height !== b.info.height) {
  console.error(
    `size mismatch: ${a.info.width}x${a.info.height} vs ${b.info.width}x${b.info.height}`,
  )
  process.exit(1)
}
const { width, height } = a.info
const pixels = width * height
const out = Buffer.alloc(pixels * 3)
const buckets = { identical: 0, le3: 0, le8: 0, le32: 0, gt32: 0 }
let sum = 0
for (let i = 0; i < pixels; i++) {
  let worst = 0
  for (let c = 0; c < 3; c++)
    worst = Math.max(worst, Math.abs(a.data[i * 4 + c] - b.data[i * 4 + c]))
  sum += worst
  if (worst === 0) buckets.identical++
  else if (worst <= 3) buckets.le3++
  else if (worst <= 8) buckets.le8++
  else if (worst <= 32) buckets.le32++
  else buckets.gt32++
  out[i * 3] = worst === 0 ? 0 : Math.min(255, 64 + worst * 4)
}
const pct = (n) => `${((100 * n) / pixels).toFixed(3)}%`
console.log(
  JSON.stringify({
    size: `${width}x${height}`,
    identical: pct(buckets.identical),
    within3: pct(buckets.identical + buckets.le3),
    within8: pct(buckets.identical + buckets.le3 + buckets.le8),
    within32: pct(pixels - buckets.gt32),
    over32: pct(buckets.gt32),
    meanWorstChannelDelta: +(sum / pixels).toFixed(4),
  }),
)
if (heatmap)
  await sharp(out, { raw: { width, height, channels: 3 } })
    .png()
    .toFile(heatmap)
