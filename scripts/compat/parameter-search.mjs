// 只执行项目隔离环境里已安装的 ComfyUI 前端搜索函数和对应的 Fuse 模块。
// 测试数据是合成表单，不读取用户工作流。升级前端后需重新确认函数及依赖边界。
import { readFileSync, readdirSync } from 'node:fs'
import { strict as assert } from 'node:assert'
const base = new URL('../../target/test-venv/Lib/site-packages/comfyui_frontend_package/static/assets/', import.meta.url)
function asset(prefix, suffix) {
  const files = readdirSync(base).filter(f => f.startsWith(prefix) && f.endsWith(suffix))
  assert.equal(files.length, 1)
  return readFileSync(new URL(files[0], base), 'utf8')
}
const vendor = JSON.parse(asset('vendor-vueuse-', '.js.map'))
const ix = vendor.sources.findIndex(s => s.endsWith('/fuse.js/dist/fuse.mjs'))
assert.ok(ix >= 0)
const source = Buffer.from(vendor.sourcesContent[ix]).toString('base64')
const { default: Fuse } = await import('data:text/javascript;base64,' + source)
const graph = asset('GraphView-', '.js')
const start = graph.indexOf('function searchWidgets(')
const end = graph.indexOf('function flatAndCategorizeSelectedItems(', start)
assert.ok(start >= 0 && end > start && end - start < 3000)
assert.ok(graph.includes('r as Gt,') && graph.slice(start,end).includes('new Gt('))
const search = Function('Gt', graph.slice(start, end) + ';return searchWidgetsAndNodes')(Fuse)
const fixture = JSON.parse(readFileSync(new URL('parameter-search.json', import.meta.url)))
const widgets = fixture.fields.map(widget => ({ widget }))
const node = { id: 7, getTitle: () => fixture.title }
for (const [query, expected] of Object.entries(fixture.cases)) {
  const hits = search([{ node, widgets }], query).flatMap(x => x.widgets.map(w => w.widget.name))
  assert.deepEqual(hits, expected, query)
}
console.log('original_search_widgets cases=' + Object.keys(fixture.cases).length + ' fields=' + widgets.length + ' ordered=match')

// 测试当前画布完整顺序及逆序选区。用示例的端口签名重建普通控件，
// 不启动推理，不把前端的生成策略误作 Python 输入。
const scene = JSON.parse(readFileSync(new URL('../../examples/parameter-groups.json', import.meta.url)))
const cases = JSON.parse(readFileSync(new URL('parameter-groups.json', import.meta.url)))
const forms = scene.nodes.map(n => {
  const widgets = [...n.inputs, {name: 'control_after_generate', type: 'COMBO'}].map(({ name, type }, slot) => ({
    slot, widget: {name, value: n.widgets_values[slot],
      type: {STRING: 'customtext', COMBO: 'combo', INT: 'number'}[type]}
  }))
  return {node: {id:n.id, getTitle: () => n.title}, widgets}
})
for (const {selection, query, matches} of cases) {
  const nodes = selection.map(id => forms.find(x => x.node.id === id))
  const hits = search(nodes, query).map(({node, widgets}) => [node.id, widgets.map(w => w.slot)])
  assert.deepEqual(hits, matches, query)
}
console.log('original_group_search cases=' + cases.length + ' groups=' + forms.length + ' ordered=match')
