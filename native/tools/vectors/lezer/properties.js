// YAML support for the native properties editor. Parse the data as YAML nodes
// so scalar updates retain comments, quotes, and the other fields.
import { Document, isMap, isScalar, isSeq, parseDocument } from 'yaml'
import { yamlLines } from '../../../../src/shared/frontmatter.ts'

function parse(source) {
  const doc = parseDocument(yamlLines(source), { prettyErrors: false })
  if (doc.errors.length) throw new Error(doc.errors[0].message)
  if (doc.contents !== null && !isMap(doc.contents)) {
    throw new Error('Properties must be a YAML mapping.')
  }
  return doc
}

function respond(action) {
  try {
    return JSON.stringify({ value: action() })
  } catch (error) {
    return JSON.stringify({ error: String(error.message ?? error) })
  }
}

function describe(node) {
  if (isScalar(node)) {
    const value = node.value
    if (typeof value === 'string') return ['text', value]
    if (typeof value === 'number' && Number.isFinite(value)) {
      return ['number', String(value)]
    }
    if (typeof value === 'boolean') return ['boolean', String(value)]
  }
  if (isSeq(node)) return ['list', `${node.items.length} items`]
  if (isMap(node)) return ['object', `${node.items.length} fields`]
  return ['yaml', 'Edit in YAML']
}

globalThis.previewPropertyList = (source) =>
  respond(() => {
    const doc = parse(source)
    return (doc.contents?.items ?? []).flatMap(({ key, value }) =>
      isScalar(key) && typeof key.value === 'string'
        ? [[key.value, ...describe(value)]]
        : [],
    )
  })

globalThis.previewUpdateProperty = (source, key, kind, text, create) =>
  respond(() => {
    const doc = parse(source)
    if (create === doc.has(key)) {
      throw new Error(
        create ? 'This property already exists.' : 'Property not found.',
      )
    }
    let value
    switch (kind) {
      case 'text':
        value = text
        break
      case 'number':
        value = Number(text)
        if (!text.trim() || !Number.isFinite(value)) {
          throw new Error('Enter a finite number.')
        }
        break
      case 'boolean':
        value = text === 'true'
        break
      case 'list':
        value = []
        break
      case 'object':
        value = {}
        break
      default:
        throw new Error('Choose a property type.')
    }
    const old = doc.get(key, true)
    const yaml = yamlLines(source)
    if (!create && isScalar(old) && old.range && !old.tag && !old.anchor) {
      const [start, end] = old.range
      if (start < end && !yaml.slice(start, end).includes('\n')) {
        const scalar = new Document(value)
        if (typeof value === 'string') {
          scalar.contents.type = old.type?.startsWith('QUOTE')
            ? old.type
            : 'QUOTE_DOUBLE'
        }
        const replacement = scalar.toString({ lineWidth: 0 }).trimEnd()
        return yaml.slice(0, start) + replacement + yaml.slice(end)
      }
    }
    doc.set(key, value)
    return doc.toString({ lineWidth: 0 })
  })

globalThis.previewValidateProperties = (source) =>
  respond(() => {
    parse(source)
    return true
  })

globalThis.previewPropertyTags = (source) => {
  try {
    const normalized = yamlLines(source)
    const tags = parse(normalized).get('tags', true)
    const nodes = isSeq(tags) ? tags.items : [tags]
    return nodes.flatMap((node) => {
      if (!isScalar(node) || typeof node.value !== 'string' || !node.range)
        return []
      return node.value
        .split(/[,\s]+/u)
        .filter(
          (tag) =>
            /^#?[\p{L}\p{N}_-]+(?:\/[\p{L}\p{N}_-]+)*$/u.test(tag) &&
            /[\p{L}_]/u.test(tag),
        )
        .map((tag) => [
          tag,
          String(normalized.slice(0, node.range[0]).split('\n').length - 1),
        ])
    })
  } catch {
    return []
  }
}
