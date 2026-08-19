// Checks VitePress's dead-link detection cannot do, because it only scans
// Markdown content:
//
//   1. every nav/sidebar `link:` in the config resolves to a real page;
//   2. all locales carry the same set of pages.
//
// Both have gone wrong: zh-CN and zh-HK once shipped with a sidebar entry for a
// page that existed only in English, giving Chinese readers a 404 while every
// build passed.
//
// The config is read as text rather than imported: it is TypeScript, and this
// script should not need a TS loader to run.
//
// Run with `npm run check` (also runs in CI before the build).

import { readdirSync, existsSync, readFileSync, statSync } from 'node:fs'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const LOCALES = ['zh-CN', 'zh-HK'] // compared against the English root
const problems = []

/**
 * Resolve a site-absolute link to the file VitePress would serve: a Markdown
 * page, or a static file under public/ (which is copied verbatim into the
 * build — /api/ is the rustdoc landing page, not a page of its own).
 */
function resolves(link) {
  const rel = link.replace(/^\/+|\/+$/g, '')
  const candidates = rel
    ? [
        join(root, `${rel}.md`),
        join(root, rel, 'index.md'),
        join(root, 'public', rel),
        join(root, 'public', rel, 'index.html'),
      ]
    : [join(root, 'index.md')]
  return candidates.some((p) => existsSync(p))
}

// ---- 1. config links ----------------------------------------------------
const configPath = join(root, '.vitepress', 'config.mts')
const config = readFileSync(configPath, 'utf8')
const links = new Set(
  [...config.matchAll(/\blink:\s*['"](\/[^'"]*)['"]/g)].map((m) => m[1]),
)

if (links.size === 0) {
  problems.push('no nav/sidebar links found in config.mts — has the format changed?')
}
for (const link of [...links].sort()) {
  if (!resolves(link)) problems.push(`sidebar/nav link has no page: ${link}`)
}

// ---- 2. locale parity ---------------------------------------------------
const pagesOf = (locale) => {
  const dir = locale ? join(root, locale, 'guide') : join(root, 'guide')
  if (!existsSync(dir) || !statSync(dir).isDirectory()) return null
  return new Set(readdirSync(dir).filter((f) => f.endsWith('.md')))
}

const english = pagesOf('')
if (!english) {
  problems.push('no guide/ directory for the English root')
} else {
  for (const locale of LOCALES) {
    const pages = pagesOf(locale)
    if (!pages) {
      problems.push(`${locale}: no guide/ directory`)
      continue
    }
    const missing = [...english].filter((p) => !pages.has(p)).sort()
    const extra = [...pages].filter((p) => !english.has(p)).sort()
    if (missing.length) problems.push(`${locale}/guide: missing ${missing.join(', ')}`)
    if (extra.length) {
      problems.push(`${locale}/guide: has no English counterpart: ${extra.join(', ')}`)
    }
  }
}

// ---- report -------------------------------------------------------------
if (problems.length) {
  console.error(`✗ ${problems.length} problem(s):\n`)
  for (const p of problems) console.error(`  ${p}`)
  process.exit(1)
}
console.log(
  `✓ ${links.size} config links resolve; ${LOCALES.length + 1} locales carry the same ${english.size} pages`,
)
