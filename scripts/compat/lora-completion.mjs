// 在无网络的 JS 上下文运行固定版本的插件补全方法。只提供文本框、光标和
// 合成的单模型权重响应，原版的分词、匹配和写入逻辑不在此重新实现。
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { strict as assert } from "node:assert";
import vm from "node:vm";

const source = readFileSync(process.argv[2]);
assert.equal(createHash("sha256").update(source).digest("hex"),
  "5792dab71ead1663256380ac38a39b5e41e1aa98f503a0826c9c9b7e04777951");
const src = source.toString("utf8");
const section = (start, end) => {
  const a = src.indexOf(start), b = src.indexOf(end, a);
  assert(a >= 0 && b > a, start);
  return src.slice(a, b);
};
const cases = JSON.parse(readFileSync(new URL("./lora-completion.json", import.meta.url)));
const result = await vm.runInNewContext([
  "let tips; const api={fetchApi:async()=>({ok:true,json:async()=>({success:true,usage_tips:JSON.stringify(tips)})})}; const getAutocompleteAppendCommaPreference=()=>true;",
  "class Event {} const isWildcardInfoItem=()=>false;",
  section("function parseUsageTipNumber(", "async function _fetchLoraSyntaxFormat("),
  " _loraSyntaxFormatCache = 'full_path';",
  section("function formatAutocompleteInsertion(", "// Matches a complete"),
  section("const MODEL_BEHAVIORS = ", "function getModelBehavior("),
  section("class AutoComplete {", "export {"),
  String.raw`
  (async () => {
    const output = [];
    for (const c of cases) {
      tips = c.tips;
      const inputElement = {
        value:c.prefix+c.suffix, focus(){}, dispatchEvent(){},
        setSelectionRange(a,b){this.position=a}
      };
      const instance = Object.assign(Object.create(AutoComplete.prototype), {
        inputElement, helper:{getBeforeCursor:()=>c.prefix}, getCaretPosition:()=>c.prefix.length,
        modelType:"loras", behavior:MODEL_BEHAVIORS.loras, hide(){}, _storeLastAcceptedBoundary(){}
      });
      const q = instance.getSearchTerm(inputElement.value);
      const match = instance._matchItem(c.file, q);
      await instance.insertSelection(c.file);
      output.push([q, match.matched, inputElement.value, [...inputElement.value.slice(0,inputElement.position)].length]);
    }
    return JSON.stringify(output);
  })()
  `
].join("\n"), {cases}, {timeout:2000, codeGeneration:{strings:false,wasm:false}});
assert.deepEqual(JSON.parse(result), cases.map(c=>[c.query,c.matches,c.result,c.caret]));
console.log("lora_manager_original cases="+cases.length+" query=match inserts=match caret=match");

// 同一提交的插件合并器优先保留列表中已有的顺序。项目测试用例
// lora_completion_preserves_loaded_order 另核对未识别字段和禁用开关。
if (process.argv[3]) {
  const utils = readFileSync(process.argv[3]);
  assert.equal(createHash("sha256").update(utils).digest("hex"),
    "a2d18b659969ce7171861380baab007dbca3c9cf2ea68fc550e787d28a4f8f5d");
  const data = utils.toString("utf8");
  const pattern = data.match(/export (const LORA_PATTERN = .+;)/)[1];
  const body = data.slice(data.indexOf("export function mergeLoras(")+7,
    data.indexOf("/**", data.indexOf("export function mergeLoras(")));
  const rows = vm.runInNewContext(pattern + "\n" + body
    + '\nJSON.stringify(mergeLoras("<lora:a:1> <lora:b:0.7>, <lora:c:1>,",'
    + '[{name:"b",strength:"0.700"},{name:"a",strength:1,active:false}]))',
    {}, {timeout:2000,codeGeneration:{strings:false,wasm:false}});
  assert.deepEqual(JSON.parse(rows).map(r=>[r.name,r.strength,r.active]),
    [["b","0.700",true],["a",1,false],["c",1,true]]);
  console.log("lora_manager_merge order=b,a,c retained_precision=true muted_preserved=true");
}
