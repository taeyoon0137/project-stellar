// 화면(DOM)만 다룹니다. 계산은 compute.js → WASM이 합니다(XXI.3.4, ADR-0140 결정 5).
import { loadCompute, summarize } from "./compute.js";

function render(root, summary) {
  root.replaceChildren();
  const list = document.createElement("dl");
  for (const [label, value] of [
    ["값 개수", summary.count],
    ["합", summary.sum],
    ["첫 값", summary.first],
  ]) {
    const term = document.createElement("dt");
    term.textContent = label;
    const detail = document.createElement("dd");
    detail.textContent = String(value);
    list.append(term, detail);
  }
  root.append(list);
}

const compute = await loadCompute();
const values = Float32Array.from({ length: 100_000 }, (_, i) => (i % 7) * 0.25);
render(document.getElementById("app"), summarize(compute, values, 2));
