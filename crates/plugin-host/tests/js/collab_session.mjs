// SDK 협업 session 흐름(XXI.6.1). Rust test(`collab_api.rs`)가 Host session과 줄 단위로 이어 줍니다.
// stdin 첫 줄 "START <document> <node>", 그다음 줄은 Host 메시지(응답·event). stdout 한 줄 = Host 요청 또는 상태
// ("STARTED", "APPLIED", 마지막 "RESULT <json>").
import * as readline from "node:readline";
import { createHostClient } from "../../../../sdk/plugin/stellar-host-api.js";
import { createCollaborationSession } from "../../../../sdk/plugin/collab.js";

let deliver = () => {};
let started;
const startLine = new Promise((resolve) => {
  started = resolve;
});
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  if (line.startsWith("START ")) {
    started(line.split(" ").slice(1));
  } else {
    deliver(line);
  }
});

const client = createHostClient({
  send: (message) => process.stdout.write(message + "\n"),
  onMessage: (handler) => {
    deliver = handler;
  },
});

function signal() {
  let resolve;
  const promise = new Promise((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

const local = [];
const firstLocal = signal();
const presence = signal();
const session = createCollaborationSession(client, {
  onLocalChanges(changes) {
    local.push({ kinds: changes.changes.map((c) => c.kind), base: changes.base_revision });
    firstLocal.resolve();
  },
  onSessionState(state) {
    if (state.selection_total === 3) {
      presence.resolve(state);
    }
  },
  onError(error) {
    process.stderr.write(`collab 오류: ${error?.code ?? error}\n`);
    process.exit(1);
  },
});

const [document, node] = await startLine;
const begin = await session.start();
if (begin.session.sequence !== 0) {
  throw new Error("처음 session 상태 sequence는 0");
}
process.stdout.write("STARTED\n");
await firstLocal.promise;
const applied = await session.applyRemote(document, [{ kind: "rename", node, name: "원격" }]);
process.stdout.write("APPLIED\n");
const state = await presence.promise;
const final = await session.pull();
session.stop();
process.stdout.write(
  "RESULT " +
    JSON.stringify({
      local,
      applied_changes: applied.change_count,
      presence_selection: state.selection_total,
      final_changes: final.change_count,
    }) +
    "\n",
);
process.exit(0);
