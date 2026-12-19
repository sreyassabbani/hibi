// Renders page.html in Hibi's Electron at 600x400 (2x) in light and dark, writing
// electron-<theme>.png and the block boxes (.json) to $OUT (default: this folder).
// Usage: env -u ELECTRON_RUN_AS_NODE node_modules/electron/dist/Electron.app/Contents/MacOS/Electron native/spike/parity/electron-reference.cjs
const { app, BrowserWindow } = require('electron')
const fs = require('node:fs')
const path = require('node:path')
app.setPath(
  'userData',
  fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'hibi-ref-')),
)
app.whenReady().then(async () => {
  const out = process.env.OUT || __dirname
  // One window for every theme: destroying and reloading raced the file loader.
  const w = new BrowserWindow({
    width: 600,
    height: 400,
    show: false,
    useContentSize: true,
    webPreferences: { backgroundThrottling: false },
  })
  await w.loadFile(path.join(__dirname, 'page.html'))
  for (const theme of (process.env.THEMES || 'light,dark').split(',')) {
    await w.webContents.executeJavaScript(
      `document.body.className = ${JSON.stringify(theme)}; document.fonts.ready.then(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))`,
    )
    const boxes = await w.webContents.executeJavaScript(
      `[...document.body.children].map((e) => { const r = e.getBoundingClientRect(); return { tag: e.tagName, x: r.x, y: r.y, w: r.width, h: r.height } })`,
    )
    const img = await w.webContents.capturePage()
    fs.writeFileSync(path.join(out, `electron-${theme}.png`), img.toPNG())
    fs.writeFileSync(
      path.join(out, `electron-${theme}.json`),
      JSON.stringify({ size: img.getSize(), boxes }, null, 1),
    )
    console.log(theme, JSON.stringify(img.getSize()))
  }
  app.quit()
})
