import assert from 'node:assert/strict'
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  electron,
  showTestWindows,
  waitForFormattedEditor,
} from '../../../tests/electron.mjs'

// Use a built desktop checkout. The script prints the temporary capture directory.
const checkout = fileURLToPath(new URL('../../../', import.meta.url))
const noteName = 'Field notes.md'
const notes = {
  'Reading list.md':
    '# Reading list\n\n- A guide to the estuary\n- Coastal plants\n',
  'Trip plan.md': '# Trip plan\n\nMeet at the trailhead at 8 a.m.\n',
  [noteName]: `# Field notes

We took the **north trail** at low tide. The wind dropped after sunrise, and the inlet was quiet enough to hear the terns.

## Along the inlet

- [x] Mark the tide line on the map
- [ ] Bring a hand lens on the next visit

> The best view is just past the footbridge, where the reeds open up.

See [[Trip plan]] for the route and [Reading list](Reading%20list.md) for background.

| Site | Observation |
| --- | --- |
| Footbridge | Terns over shallow water |
| North bank | Glasswort along the path |
`,
}

assert.ok(!showTestWindows, 'Run locally without HIBI_TEST_SHOW_WINDOWS')
const temp = await realpath(
  await mkdtemp(join(tmpdir(), 'hibi-electron-reference-')),
)
const output = join(temp, 'captures')
const scratch = join(temp, 'scratch')

try {
  const workspace = join(scratch, 'Coastal notes')
  await mkdir(join(workspace, 'Archive'), { recursive: true })
  await mkdir(output)
  for (const [name, markdown] of Object.entries(notes)) {
    await writeFile(join(workspace, name), markdown)
  }
  await writeFile(
    join(workspace, 'Archive', 'Survey.md'),
    '# Survey\n\nLast spring’s visit.\n',
  )

  for (const mode of ['light', 'dark']) {
    const profile = join(scratch, mode)
    console.log(`Capturing ${mode}…`)
    const app = await electron.launch({
      args: [checkout, `--user-data-dir=${profile}`],
      colorScheme: null,
      timeout: 15000,
    })
    try {
      const page = await app.firstWindow({ timeout: 15000 })
      const errors = []
      page.on('pageerror', (error) => errors.push(error.message))
      page.setDefaultTimeout(10000)
      await waitForFormattedEditor(app, page)

      // Stub the folder picker, as in the desktop workspace tests.
      await app.evaluate(({ dialog }, folder) => {
        dialog.showOpenDialog = async () => ({
          canceled: false,
          filePaths: [folder],
        })
      }, workspace)
      await page.evaluate(
        async ({ names, mode }) => {
          await window.hibi.openWorkspace()
          for (const name of names) await window.hibi.openWorkspaceFile(name)
          localStorage.setItem(
            'hibi-colorscheme',
            JSON.stringify({
              mode,
              light: 'hibi-light',
              dark: 'hibi-dark',
            }),
          )
        },
        { names: Object.keys(notes), mode },
      )
      await page.reload({ timeout: 15000 })
      await waitForFormattedEditor(app, page)

      const sidebar = page.getByRole('complementary', {
        name: 'Workspace files',
      })
      if (!(await sidebar.isVisible())) {
        await page
          .getByRole('button', { name: 'Toggle workspace sidebar' })
          .click()
      }
      await sidebar
        .getByRole('treeitem', { name: noteName, exact: true })
        .waitFor()
      const archive = sidebar.getByRole('treeitem', {
        name: 'Archive',
        exact: true,
      })
      await archive.click()
      await sidebar
        .getByRole('treeitem', { name: 'Survey.md', exact: true })
        .waitFor()

      await page.locator(`html[data-colorscheme="hibi-${mode}"]`).waitFor()
      await page
        .locator('.cm-content')
        .getByText('Along the inlet', { exact: true })
        .waitFor()
      await page.waitForFunction(
        (count) => document.querySelectorAll('.document-tab').length === count,
        Object.keys(notes).length,
      )
      await page.mouse.move(0, 0)
      await archive.evaluate(async (row) => {
        await document.fonts.ready
        await Promise.allSettled(
          row
            .getAnimations({ subtree: true })
            .map((animation) => animation.finished),
        )
      })

      const state = await page.evaluate(async () => ({
        theme: document.documentElement.dataset.colorscheme,
        viewport: {
          width: innerWidth,
          height: innerHeight,
          scale: devicePixelRatio,
        },
        note: (await window.hibi.getDocument()).name,
        tabs: [...document.querySelectorAll('.document-tab')].map((tab) => ({
          label: tab.textContent.trim(),
          active: tab.dataset.active === 'true',
        })),
      }))
      assert.equal(state.note, noteName)
      assert.deepEqual(
        state.tabs.map(({ label }) => label).sort(),
        Object.keys(notes).sort(),
      )
      assert.deepEqual(
        state.tabs.filter(({ active }) => active).map(({ label }) => label),
        [noteName],
      )
      const frame = await app.evaluate(async ({ BrowserWindow }) => {
        const window = BrowserWindow.getAllWindows()[0]
        if (window.isVisible() || window.isFocused())
          throw new Error('Expected a hidden Hibi window')
        const image = await window.webContents.capturePage(undefined, {
          stayHidden: true,
        })
        if (image.isEmpty())
          throw new Error('Electron returned an empty screenshot')
        return { size: image.getSize(), png: image.toPNG().toString('base64') }
      })
      assert.deepEqual(errors, [], 'unexpected renderer errors')
      await writeFile(
        join(output, `${mode}.png`),
        Buffer.from(frame.png, 'base64'),
      )
      await writeFile(
        join(output, `${mode}.json`),
        `${JSON.stringify({ ...state, pixels: frame.size }, null, 2)}\n`,
      )
    } finally {
      await app.close()
    }
  }

  console.log(output)
} finally {
  await rm(scratch, { recursive: true, force: true })
}
