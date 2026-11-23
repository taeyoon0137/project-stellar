// 예제 협업 플러그인 화면(DOM). 상태 표시만 합니다(XXI.6.3).

/** peer presence와 전송·적용 수를 그립니다. */
export function renderStatus(root, provider) {
  root.replaceChildren();
  const counts = document.createElement("p");
  counts.textContent = `보냄 ${provider.counts.sent} · 적용 ${provider.counts.applied} · 바꾸지 못함 ${provider.counts.unsupported}`;
  const list = document.createElement("ul");
  for (const [peer, presence] of provider.peers) {
    const item = document.createElement("li");
    item.textContent = `${peer}: 선택 ${presence.selection.length}개`;
    list.append(item);
  }
  root.append(counts, list);
}
