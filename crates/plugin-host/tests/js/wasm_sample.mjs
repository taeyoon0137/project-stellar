// 예제 WASM batch 플러그인의 계산 경로를 node로 실행합니다(XXI.3.4 sample plugin). DOM이 없는 compute.js만 부릅니다.
// `node wasm_sample.mjs <package 디렉터리>`. 끝나면 "RESULT <json>"을 씁니다.
import { readFile } from "node:fs/promises";
import { pathToFileURL, fileURLToPath } from "node:url";
import path from "node:path";

const root = path.resolve(process.argv[2]);
const { loadCompute, summarize } = await import(pathToFileURL(path.join(root, "ui/compute.js")).href);
const fetched = [];
// package origin(여기서는 file:// package 디렉터리) 안 파일만 읽는 fetch.
const packageFetch = async (url) => {
  const file = fileURLToPath(url);
  if (!file.startsWith(root + path.sep)) {
    throw new Error("package 밖 요청");
  }
  fetched.push(path.relative(root, file));
  return new Response(await readFile(file), { headers: { "content-type": "application/wasm" } });
};
const compute = await loadCompute({ fetch: packageFetch });
const values = Float32Array.from({ length: 100_000 }, (_, i) => (i % 7) * 0.25);
const summary = summarize(compute, values, 2);
// 기대 합: WASM `sum_f32`와 같은 순서의 f32 누적(값마다 `Math.fround`)입니다. JS가 계산 결과를 그대로 읽는지 봅니다.
let expected = 0;
for (const v of values) {
  expected = Math.fround(expected + Math.fround(v * 2));
}
process.stdout.write("RESULT " + JSON.stringify({ ...summary, expected, fetched }) + "\n");
