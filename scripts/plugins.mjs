import { readFile, writeFile, mkdir, readdir } from 'node:fs/promises'
import { join } from 'node:path'
import ts from 'typescript'
import { zipSync } from 'fflate'

const target = 'artifacts/plugins'
for (const dir of await readdir('plugins', { withFileTypes: true })) {
  if (!dir.isDirectory() || dir.name.startsWith('.')) continue
  const base = join('plugins', dir.name)
  const raw = await readFile(join(base, 'manifest.json'))
  const manifest = JSON.parse(raw)
  if (manifest.id !== dir.name || !/^[a-z][a-z0-9-]+$/.test(manifest.id))
    throw Error('Invalid plugin directory')
  const files = { 'manifest.json': raw }
  for (const name of ['backend', 'renderer']) {
    if (!manifest[name]) continue
    const fileName = join(base, 'src', name + '.mts')
    const text = await readFile(fileName, 'utf8')
    const source = ts.createSourceFile(fileName, text, ts.ScriptTarget.Latest, true)
    const check = (node) => {
      if (ts.isImportDeclaration(node)) {
        if (!node.importClause?.isTypeOnly || node.moduleSpecifier.text !== '@h/plugin-sdk')
          throw Error('Plugin imports must be SDK types: ' + fileName)
      }
      if (
        (ts.isExportDeclaration(node) && node.moduleSpecifier) ||
        ts.isImportEqualsDeclaration(node) ||
        node.kind === ts.SyntaxKind.ImportKeyword ||
        (ts.isIdentifier(node) && node.text === 'require')
      )
        throw Error('Each plugin entry must be self-contained: ' + fileName)
      ts.forEachChild(node, check)
    }
    check(source)
    const { outputText } = ts.transpileModule(text, {
      fileName,
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        module: ts.ModuleKind.ESNext,
        verbatimModuleSyntax: true,
      },
    })
    files[name + '.mjs'] = Buffer.from(outputText)
  }
  const dest = join(target, manifest.id)
  await mkdir(dest, { recursive: true })
  for (const [key, data] of Object.entries(files)) await writeFile(join(dest, key), data)
  await writeFile(dest + '.zip', zipSync(files, { mtime: new Date(2000, 0, 1) }))
  console.log('Built', dest + '.zip')
}
