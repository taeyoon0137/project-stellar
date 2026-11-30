// 예제 협업 플러그인 시작점(WebView). Host transport는 WebView 연결이 `globalThis.stellarHostTransport`에 주입합니다
// (ADR-0140 결정 6). 원격 전달은 같은 origin의 BroadcastChannel을 쓰는 검증용 relay입니다. Stellar 공식 service는 없고,
// 실제 provider는 이 relay를 자기 service(`network` 권한) 연결로 바꿉니다.
import { createHostClient } from "./sdk/stellar-host-api.js";
import { createCollabProvider } from "./provider.js";
import { renderStatus } from "./view.js";

function broadcastRelay(name) {
  const channel = new BroadcastChannel(name);
  return {
    send: (message) => channel.postMessage(message),
    onMessage: (handler) => {
      channel.onmessage = (event) => handler(event.data);
    },
  };
}

const root = document.getElementById("app");
const client = createHostClient(globalThis.stellarHostTransport);
const peer = crypto.randomUUID();
const provider = createCollabProvider({
  client,
  relay: broadcastRelay("com.example.collab-sample"),
  peer,
  onStatus: () => renderStatus(root, provider),
});
await provider.start();
