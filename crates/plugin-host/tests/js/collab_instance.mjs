// 예제 협업 플러그인 한 instance(XXI.6.3 two-instance smoke). WebView 대신 node에서 package의 provider와 SDK 사본을
// 실행합니다. `node collab_instance.mjs <package 디렉터리> <peer>`.
//
// stdin: "H <json>"(Host 응답·event), "R <json>"(다른 instance의 relay 메시지), "SYNC"(쌓인 pull 뒤 상태 알림).
// stdout: "H <json>"(Host 요청), "R <json>"(relay로 보낼 메시지), "S <json>"(provider 상태 {type, ...}).
import * as readline from "node:readline";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [root, peer] = process.argv.slice(2);
const load = (rel) => import(pathToFileURL(path.join(path.resolve(root), rel)).href);
const { createHostClient } = await load("ui/sdk/stellar-host-api.js");
const { createCollabProvider } = await load("ui/provider.js");

const out = (prefix, value) => process.stdout.write(`${prefix} ${value}\n`);
let deliverHost = () => {};
let deliverRelay = () => {};
const client = createHostClient({
  send: (message) => out("H", message),
  onMessage: (handler) => {
    deliverHost = handler;
  },
});
const relay = {
  send: (message) => out("R", JSON.stringify(message)),
  onMessage: (handler) => {
    deliverRelay = handler;
  },
};
const provider = createCollabProvider({
  client,
  relay,
  peer,
  onStatus: (type, detail) => out("S", JSON.stringify({ type, ...detail })),
});

readline
  .createInterface({ input: process.stdin })
  .on("line", (line) => {
    if (line.startsWith("H ")) {
      deliverHost(line.slice(2));
    } else if (line.startsWith("R ")) {
      deliverRelay(JSON.parse(line.slice(2)));
    } else if (line === "SYNC") {
      provider.sync().catch((error) => out("S", JSON.stringify({ type: "error", code: error?.code ?? "unknown" })));
    }
  })
  .on("close", () => {
    provider.stop();
    process.exit(0);
  });

await provider.start();
