import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import test from 'node:test'
import {
  after,
  before,
  electron,
  openInDocumentEditor,
  waitForAsync,
  waitForDocumentEditor,
} from './electron.mjs'
import { clickMenu, pressShortcut } from './keyboard.mjs'

const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
let app, page, folder
before(
  async () => {
    folder = await mkdtemp(join(tmpdir(), 'hibi-drag-structure-'))
    await mkdir(join(folder, 'profile'))
    await writeFile(
      join(folder, 'profile', 'addons.json'),
      JSON.stringify({ 'block-drag': true }),
    )
    app = await electron.launch({
      args: [resolve('.'), `--user-data-dir=${join(folder, 'profile')}`],
    })
    await app.evaluate(({ dialog }) => {
      dialog.showMessageBox = async () => ({ response: 1 })
    })
    page = await app.firstWindow()
    page.setDefaultTimeout(20000)
    await waitForDocumentEditor(app, page)
    await page.reload()
    await waitForDocumentEditor(app, page)
    const session = await page.context().newCDPSession(page)
    await session.send('Emulation.setFocusEmulationEnabled', { enabled: true })
  },
  { timeout: 90000 },
)
after(
  async () => {
    await app?.close()
    if (folder) await rm(folder, { recursive: true, force: true })
  },
  { timeout: 30000 },
)

async function open(name, doc, token) {
  const file = join(folder, name)
  await writeFile(file, doc)
  await app.evaluate(({ dialog }, path) => {
    dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [path] })
  }, file)
  await openInDocumentEditor(app, page, async () => {
    await pressShortcut(app, `${mod}+o`)
    await waitForAsync(
      page,
      async ({ name, doc }) => {
        const current = await window.hibi.getDocument()
        return current.name === name && current.markdown === doc
      },
      { name, doc },
    )
  })
  await page
    .locator('.rich-pane:not([inert]) .cm-line', { hasText: token })
    .waitFor()
}

async function hover(token) {
  await page
    .locator('.rich-pane:not([inert]) .block-drag-handle')
    .waitFor({ state: 'attached' })
  const line = page.locator('.rich-pane:not([inert]) .cm-line', {
    hasText: token,
  })
  await line.waitFor()
  const { x, y } = await line.evaluate(
    (el) =>
      new Promise((resolve) => {
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            const content = el.closest('.cm-content')
            const columnLeft =
              content.getBoundingClientRect().left +
              Number.parseFloat(getComputedStyle(content).paddingLeft)
            const box = el.getBoundingClientRect()
            const top = Number.parseFloat(el.style.paddingTop) || 0
            resolve({ x: columnLeft - 30, y: box.top + top + 14 })
          }),
        )
      }),
  )
  await page.mouse.move(0, 0)
  await page.mouse.move(x, y)
  await page.waitForFunction(() => {
    const handle = document.querySelector(
      '.rich-pane:not([inert]) .block-drag-handle',
    )
    return handle && getComputedStyle(handle).visibility === 'visible'
  })
  return line
}
test('hovered task handles leave checkboxes clickable in plain and nested containers', {
  timeout: 90000,
}, async () => {
  for (const [name, doc] of [
    ['plain', '- [ ] first task\n- [ ] second task\n'],
    ['quote', '> - [ ] first task\n> - [ ] second task\n'],
    ['nested', '- parent\n  - [ ] first task\n  - [ ] second task\n'],
  ]) {
    await open(`${name}.md`, doc, 'second task')
    const line = await hover('second task')
    const checkbox = line.locator('input.hibi-lp-task')
    const box = await checkbox.boundingBox()
    const handle = await page
      .locator('.rich-pane:not([inert]) .block-drag-handle')
      .boundingBox()
    assert.ok(
      handle.x + handle.width <= box.x,
      JSON.stringify({ name, handle, box }),
    )
    const x = box.x + box.width / 2,
      y = box.y + box.height / 2
    assert.equal(
      await page.evaluate(
        ({ x, y }) =>
          document.elementFromPoint(x, y)?.matches('input.hibi-lp-task'),
        { x, y },
      ),
      true,
    )
    await page.mouse.click(x, y)
    await waitForAsync(
      page,
      async (doc) =>
        (await window.hibi.getDocument()).markdown ===
        doc.replace('- [ ] second', '- [x] second'),
      doc,
    )
    assert.equal(await page.getByRole('menu').count(), 0)
  }
})
test('alert and footnote handles sit at zero indent while highlights follow the actual content offset', {
  timeout: 60000,
}, async () => {
  for (const [name, doc, token] of [
    ['alert', '> [!NOTE]\n> alert body\n', 'alert body'],
    ['footnote', 'ref[^f]\n\n[^f]: footnote body\n', 'footnote body'],
    [
      'quoted-footnote',
      '> ref[^f]\n>\n> [^f]: footnote body\n',
      'footnote body',
    ],
  ]) {
    await open(`${name}.md`, doc, token)
    const line = await hover(token)
    const box = await line.boundingBox()
    const handle = await page
      .locator('.rich-pane:not([inert]) .block-drag-handle')
      .boundingBox()
    const highlight = await page
      .locator('.rich-pane:not([inert]) .block-drag-highlight')
      .boundingBox()
    const columnLeft = await page.evaluate(() => {
      const content = document.querySelector(
        '.rich-pane:not([inert]) .cm-content',
      )
      return (
        content.getBoundingClientRect().left +
        Number.parseFloat(getComputedStyle(content).paddingLeft)
      )
    })
    assert.ok(
      Math.abs(handle.x + handle.width - (columnLeft - 12)) <= 1,
      JSON.stringify({ name, handle, columnLeft }),
    )
    assert.ok(
      Math.abs(highlight.x - (box.x - 8)) <= 1,
      JSON.stringify({ name, highlight, box }),
    )
  }
})

test('nested heading handles sit at zero indent and follow the rendered text line vertically', {
  timeout: 60000,
}, async () => {
  for (const [name, doc] of [
    ['quoted-heading', '> # nested heading\n'],
    ['item-heading', '- first\n\n  # nested heading\n'],
    ['alert-heading', '> [!NOTE]\n> # nested heading\n'],
    ['footnote-heading', 'ref[^f]\n\n[^f]: first\n\n    # nested heading\n'],
  ]) {
    await open(`${name}.md`, doc, 'nested heading')
    const line = await hover('nested heading')
    const box = await line.boundingBox()
    const handle = await page
      .locator('.rich-pane:not([inert]) .block-drag-handle')
      .boundingBox()
    const highlight = await page
      .locator('.rich-pane:not([inert]) .block-drag-highlight')
      .boundingBox()
    const columnLeft = await page.evaluate(() => {
      const content = document.querySelector(
        '.rich-pane:not([inert]) .cm-content',
      )
      return (
        content.getBoundingClientRect().left +
        Number.parseFloat(getComputedStyle(content).paddingLeft)
      )
    })
    assert.ok(
      Math.abs(handle.x + handle.width - (columnLeft - 12)) <= 1,
      JSON.stringify({ name, handle, columnLeft }),
    )
    assert.ok(
      Math.abs(handle.y - box.y) <= 1,
      JSON.stringify({ name, handle, box }),
    )
    assert.ok(
      Math.abs(highlight.x - (box.x - 8)) <= 1,
      JSON.stringify({ name, highlight, box }),
    )
  }
})

test('block highlight activates when the menu opens or during drag, and clears on close', {
  timeout: 60000,
}, async () => {
  const doc = '# First\n\nSecond paragraph\n\n- list item\n'
  await open('highlight.md', doc, 'Second paragraph')

  // Hovering inside the block text (>= zero-indent vertical line) keeps the handle hidden.
  const paragraph = page.locator('.rich-pane:not([inert]) .cm-line', {
    hasText: 'Second paragraph',
  })
  const insidePos = await paragraph.evaluate((el) => {
    const content = el.closest('.cm-content')
    const columnLeft =
      content.getBoundingClientRect().left +
      Number.parseFloat(getComputedStyle(content).paddingLeft)
    const box = el.getBoundingClientRect()
    const top = Number.parseFloat(el.style.paddingTop) || 0
    return { x: columnLeft + 40, y: box.top + top + 14 }
  })
  await page.mouse.move(insidePos.x, insidePos.y)
  await page.waitForTimeout(80)
  assert.equal(
    await page
      .locator('.rich-pane:not([inert]) .block-drag-handle')
      .evaluate((el) => getComputedStyle(el).visibility),
    'hidden',
  )

  await hover('Second paragraph')

  const highlight = page.locator(
    '.rich-pane:not([inert]) .block-drag-highlight',
  )
  assert.equal(await highlight.isVisible(), true)
  assert.equal(await highlight.getAttribute('data-active'), 'false')
  assert.equal(
    await highlight.evaluate((el) => getComputedStyle(el).pointerEvents),
    'none',
  )

  // Clicking the handle selects the block without opening a menu or outline.
  const handle = page.locator('.rich-pane:not([inert]) .block-drag-handle')
  await handle.click()
  assert.equal(await page.getByRole('menu').count(), 0)
  assert.equal(await highlight.getAttribute('data-active'), 'true')
  assert.equal(
    await highlight.evaluate((el) => getComputedStyle(el).boxShadow),
    'none',
  )

  // Pressing Escape clears the active highlight.
  await page.keyboard.press('Escape')
  await waitForAsync(
    page,
    () =>
      document
        .querySelector('.rich-pane:not([inert]) .block-drag-highlight')
        ?.getAttribute('data-active') === 'false',
  )

  // Re-selecting and clicking outside clears the active highlight too.
  await handle.click()
  assert.equal(await highlight.getAttribute('data-active'), 'true')
  await page.mouse.click(5, 5)
  await waitForAsync(
    page,
    () =>
      document
        .querySelector('.rich-pane:not([inert]) .block-drag-highlight')
        ?.getAttribute('data-active') === 'false',
  )

  // Dragging sets data-active="true" until dragend hides the highlight.
  await hover('Second paragraph')
  const transfer = await page.evaluateHandle(() => new DataTransfer())
  await handle.dispatchEvent('dragstart', { dataTransfer: transfer })
  assert.equal(await highlight.isVisible(), true)
  assert.equal(await highlight.getAttribute('data-active'), 'true')
  await handle.dispatchEvent('dragend', { dataTransfer: transfer })
  assert.equal(await highlight.isVisible(), false)
  assert.equal(await highlight.getAttribute('data-active'), 'false')
})

test('a selected nested list item highlights from its marker without hiding its text', {
  timeout: 60000,
}, async () => {
  const doc = '- parent\n\t- child item\n\t\t- deepest\n'
  await open('nested-highlight.md', doc, 'child item')
  const line = await hover('child item')
  const handle = page.locator('.rich-pane:not([inert]) .block-drag-handle')
  await handle.click()
  const highlight = page.locator(
    '.rich-pane:not([inert]) .block-drag-highlight',
  )
  assert.equal(await highlight.getAttribute('data-active'), 'true')
  const geometry = await line.evaluate((el) => {
    const range = document.createRange()
    const text = [...el.childNodes].find((node) =>
      node.textContent.includes('child'),
    )
    range.selectNodeContents(text ?? el)
    const textLeft = range.getBoundingClientRect().left
    const highlight = document
      .querySelector('.rich-pane:not([inert]) .block-drag-highlight')
      .getBoundingClientRect()
    const font = Number.parseFloat(
      getComputedStyle(el.closest('.cm-content')).fontSize,
    )
    return { textLeft, highlightLeft: highlight.left, font }
  })
  // The marker's gutter is inside the highlight, not cut off at the text.
  assert.ok(
    Math.abs(
      geometry.highlightLeft - (geometry.textLeft - 1.5 * geometry.font),
    ) <= 1,
    JSON.stringify(geometry),
  )
  // The highlight is drawn over the text, so its fill must let the text through.
  await page.waitForFunction(() => {
    const el = document.querySelector(
      '.rich-pane:not([inert]) .block-drag-highlight',
    )
    return el.getAnimations().length === 0
  })
  const color = await highlight.evaluate(
    (el) => getComputedStyle(el).backgroundColor,
  )
  const alpha = Number(
    color.match(/\/\s*([\d.]+)\s*\)$/)?.[1] ??
      color.match(/rgba\([^)]*,\s*([\d.]+)\)$/)?.[1] ??
      1,
  )
  assert.ok(alpha > 0 && alpha < 0.25, `highlight ${color}`)
  await page.keyboard.press('Escape')

  // The drag image keeps list markers in view and nested lines indented.
  await hover('parent')
  const transfer = await page.evaluateHandle(() => new DataTransfer())
  await handle.dispatchEvent('dragstart', { dataTransfer: transfer })
  const image = await page.evaluate(() => {
    const image = [...document.body.children].find(
      (el) => el.style.top === '-10000px',
    )
    const lines = [...image.children]
    return {
      gutter: Number.parseFloat(image.style.paddingLeft),
      lefts: lines.map((line) => Number.parseFloat(line.style.marginLeft)),
      display: lines.map((line) => line.style.display),
    }
  })
  await handle.dispatchEvent('dragend', { dataTransfer: transfer })
  assert.ok(image.gutter > 0, JSON.stringify(image))
  assert.equal(image.lefts.length, 3, JSON.stringify(image))
  assert.ok(
    image.lefts[0] < image.lefts[1] && image.lefts[1] < image.lefts[2],
    JSON.stringify(image),
  )
  assert.ok(
    image.display.every((d) => d === 'list-item'),
    JSON.stringify(image),
  )
})

test('enabling block drag in an open note keeps task checkboxes clickable', {
  timeout: 90000,
}, async () => {
  const doc = '- [ ] first task\n- [ ] second task\n'
  await open('activation.md', doc, 'second task')
  const toggle = async () => {
    await clickMenu(app, 'Settings')
    await page.getByRole('tab', { name: 'Addon Manager', exact: true }).click()
    const toggled = !(await page.locator('#addon-block-drag').isChecked())
    await page.locator('#addon-block-drag').click()
    // The switch stays disabled, with focus, until the addon has changed.
    await waitForAsync(
      page,
      (toggled) => {
        const control = document.getElementById('addon-block-drag')
        return control.checked === toggled && !control.disabled
      },
      toggled,
    )
    await page.keyboard.press('Escape')
    await page
      .getByRole('button', { name: 'Back to app', exact: true })
      .waitFor({ state: 'hidden' })
    await page.locator('.rich-pane:not([inert]) .cm-content').waitFor()
  }
  await toggle()
  await waitForAsync(
    page,
    () => !document.querySelector('.rich-pane:not([inert]) .block-drag-handle'),
  )
  await toggle()
  const line = await hover('second task')
  const checkbox = await line.locator('input.hibi-lp-task').boundingBox()
  const handle = await page
    .locator('.rich-pane:not([inert]) .block-drag-handle')
    .boundingBox()
  assert.ok(
    handle.x + handle.width <= checkbox.x,
    JSON.stringify({ handle, checkbox }),
  )
  await page.mouse.click(
    checkbox.x + checkbox.width / 2,
    checkbox.y + checkbox.height / 2,
  )
  await waitForAsync(
    page,
    async (doc) =>
      (await window.hibi.getDocument()).markdown ===
      doc.replace('- [ ] second', '- [x] second'),
    doc,
  )
})

test('source-prefix edits keep task controls clear of their mapped handle', {
  timeout: 90000,
}, async () => {
  const doc = '- [ ] first task\n- [ ] second task\n'
  await open('prefix.md', doc, 'second task')
  await page.getByRole('button', { name: 'Source view', exact: true }).click()
  const source = page.getByRole('textbox', {
    name: 'Markdown editor',
    exact: true,
  })
  await source.waitFor()
  await source.click()
  await page.keyboard.press(
    process.platform === 'darwin' ? 'Meta+ArrowUp' : 'Control+Home',
  )
  await page.keyboard.insertText('prefix\n\n')
  await waitForAsync(
    page,
    async (doc) =>
      (await window.hibi.getDocument()).markdown === 'prefix\n\n' + doc,
    doc,
  )
  await page.getByRole('button', { name: /^normal$/i, exact: true }).click()
  await page.locator('.editor-panes.mode-normal').waitFor()
  await page.waitForFunction(() => {
    const pane = document.querySelector('.rich-pane:not([inert])')
    return (
      pane &&
      !pane.getAnimations().length &&
      Math.abs(pane.getBoundingClientRect().left) < 1
    )
  })
  const line = await hover('second task')
  const checkbox = await line.locator('input.hibi-lp-task').boundingBox()
  const handle = await page
    .locator('.rich-pane:not([inert]) .block-drag-handle')
    .boundingBox()
  assert.ok(
    handle.x + handle.width <= checkbox.x,
    JSON.stringify({ handle, checkbox }),
  )
  await page.mouse.click(
    checkbox.x + checkbox.width / 2,
    checkbox.y + checkbox.height / 2,
  )
  await waitForAsync(
    page,
    async (doc) =>
      (await window.hibi.getDocument()).markdown ===
      'prefix\n\n' + doc.replace('- [ ] second', '- [x] second'),
    doc,
  )
})
