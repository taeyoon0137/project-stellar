// @ts-check
// 예제 협업 provider(검증용, XXI.6.3, ADR-0140 결정 7). DOM을 쓰지 않습니다.
//
// Stellar 공식 협업 service는 없습니다. 원격 전달은 `relay`(send·onMessage)로 받습니다. 실제 provider는 자기 service를
// `network` 권한으로 씁니다. 협업 metadata는 `file.*`로 플러그인 namespace(`plugins/<plugin-id>/`)에만 둡니다.
//
// local 변경(semantic diff)을 원격 command로 바꾸는 표는 예제 범위입니다(엔진 API가 아님). semantic-diff 공통 key
// `VISIBLE`(0xe001)·`LOCKED`(0xe002)·`DISPLAY_NAME`(0xe003)의 `set-property`만 바꾸고 나머지는 `unsupported`로 셉니다.
import { createCollaborationSession } from "./sdk/collab.js";

/**
 * @typedef {import("./sdk/stellar-host-api.js").DocumentChanges} DocumentChanges
 * @typedef {import("./sdk/stellar-host-api.js").Json} Json
 * @typedef {import("./types.d.ts").CollabProviderOptions} CollabProviderOptions
 * @typedef {import("./types.d.ts").CollabProvider} CollabProvider
 * @typedef {import("./types.d.ts").PeerPresence} PeerPresence
 * @typedef {import("./types.d.ts").RelayMessage} RelayMessage
 */

/** 협업 metadata 파일(플러그인 namespace 상대 경로). */
export const METADATA_FILE = "session.json";

/** @type {Record<string, (node: string, value: Json) => Json>} */
const COMMANDS = {
  "0xe001": (node, value) => ({ kind: "set-visible", node, visible: value }),
  "0xe002": (node, value) => ({ kind: "set-locked", node, locked: value }),
  "0xe003": (node, value) => ({ kind: "rename", node, name: value }),
};

/**
 * semantic 변경을 문서별 command로 바꿉니다. 바꿀 수 없는 변경 수도 돌려줍니다.
 * @param {DocumentChanges} changes
 * @returns {{ byDocument: Map<string, Json[]>, unsupported: number }}
 */
export function toCommands(changes) {
  /** @type {Map<string, Json[]>} */
  const byDocument = new Map();
  let unsupported = changes.truncated ? 1 : 0;
  for (const entry of changes.changes) {
    const make = entry.key === null ? undefined : COMMANDS[entry.key];
    if (entry.kind !== "set-property" || entry.document === null || entry.new === null || make === undefined) {
      unsupported += 1;
      continue;
    }
    const list = byDocument.get(entry.document) ?? [];
    list.push(make(entry.object, entry.new.value));
    byDocument.set(entry.document, list);
  }
  return { byDocument, unsupported };
}

/**
 * @param {unknown} error
 * @returns {string}
 */
function codeOf(error) {
  const code = /** @type {{ code?: unknown } | null} */ (error)?.code;
  return typeof code === "string" ? code : "unknown";
}

/**
 * 예제 provider를 만듭니다. `onStatus(type, detail)`는 화면·test가 상태를 봅니다.
 * @param {CollabProviderOptions} options
 * @returns {CollabProvider}
 */
export function createCollabProvider(options) {
  const { client, relay, peer } = options;
  const onStatus = options.onStatus ?? (() => {});
  /** @type {Map<string, PeerPresence>} */
  const peers = new Map();
  const counts = { sent: 0, applied: 0, unsupported: 0 };

  /** @type {import("./sdk/collab.js").CollaborationSession} */
  const session = createCollaborationSession(client, {
    async onLocalChanges(changes) {
      const { byDocument, unsupported } = toCommands(changes);
      counts.unsupported += unsupported;
      for (const [document, commands] of byDocument) {
        relay.send({ type: "changes", from: peer, document, commands });
        counts.sent += commands.length;
      }
      await saveMetadata();
      onStatus("sent", { ...counts, revision: changes.revision });
    },
    onSessionState(state) {
      relay.send({
        type: "presence",
        from: peer,
        document: state.document,
        selection: state.selection,
        cursor: state.cursor,
        viewport: state.viewport,
      });
    },
    onError(error) {
      onStatus("error", { code: codeOf(error) });
    },
  });

  const saveMetadata = () =>
    client.file.write({
      path: METADATA_FILE,
      text: JSON.stringify({ peer, revision: session.revision, ...counts }, null, 2) + "\n",
    });

  /** @param {RelayMessage} message */
  const receive = async (message) => {
    if (message.from === peer) {
      return;
    }
    if (message.type === "changes") {
      const applied = await session.applyRemote(message.document, message.commands);
      counts.applied += message.commands.length;
      await saveMetadata();
      onStatus("applied", { from: message.from, ...counts, revision: applied.revision });
    } else {
      peers.set(message.from, { selection: message.selection, cursor: message.cursor, viewport: message.viewport });
      onStatus("presence", { from: message.from, selection: message.selection });
    }
  };

  relay.onMessage((message) => {
    receive(message).catch((error) => onStatus("error", { code: codeOf(error) }));
  });

  return {
    peers,
    counts,
    async start() {
      const begin = await session.start();
      await saveMetadata();
      onStatus("ready", { peer, revision: begin.revision });
      return begin;
    },
    /** 쌓인 event pull까지 끝난 뒤 지금 상태를 알립니다(test 동기화용). */
    async sync() {
      const changes = await session.pull();
      onStatus("synced", { ...counts, revision: changes.revision });
    },
    stop() {
      session.stop();
    },
  };
}
