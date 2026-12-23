/* @ts-self-types="./stellar-host-api.d.ts" */
// 생성 파일입니다. schemas/plugin-host-api.idl.json에서 stellar-plugin-bindgen이 만듭니다(ADR-0097·ADR-0140).
// 손으로 고치지 않습니다.

/** Host API major version. */
export const HOST_API_VERSION = 1;

/** RPC envelope version. */
export const STELLAR_RPC_VERSION = 1;

/** Maximum UTF-8 byte length of one message. */
const MAX_MESSAGE_BYTES = 1048576;
/** Maximum JSON nesting depth and value count of one message. */
const MAX_JSON_DEPTH = 64;
const MAX_JSON_NODES = 65536;

/** 모든 method(IDL 순). */
export const METHODS = Object.freeze([
  "host.info",
  "document.read_snapshot",
  "document.watch",
  "document.changes",
  "query.tree_page",
  "query.node",
  "query.tokens",
  "query.components",
  "command.apply",
  "git.status",
  "file.read",
  "file.write",
  "file.list",
  "network.fetch",
  "session.state",
]);

/** 모든 event(IDL 순). */
export const EVENTS = Object.freeze([
  "document.changed",
  "session.changed",
]);

/** Host가 오류로 답한 호출. */
export class HostRpcError extends Error {
  constructor(error) {
    super(error.message);
    this.name = "HostRpcError";
    this.code = error.code;
    this.data = error.data;
  }
}

/** 요청 id 부여, 응답 대응, batch, 대용량 응답 조각 재조립, event 구독을 하는 client를 만듭니다. */
export function createHostClient(transport) {
  let next = 1;
  const pending = new Map();
  const listeners = new Map();

  // Mirrors the Host reader: every value counts as one node and only containers add depth.
  const exceedsJsonLimits = (text) => {
    let depth = 0;
    let nodes = 1;
    let inString = false;
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (inString) {
        if (c === "\\") {
          i++;
        } else if (c === '"') {
          inString = false;
        }
      } else if (c === '"') {
        inString = true;
      } else if (c === "[" || c === "{") {
        depth++;
        if (text[i + 1] !== "]" && text[i + 1] !== "}") {
          nodes++;
        }
      } else if (c === "]" || c === "}") {
        depth--;
      } else if (c === ",") {
        nodes++;
      }
      if (depth > MAX_JSON_DEPTH || nodes > MAX_JSON_NODES) {
        return true;
      }
    }
    return false;
  };

  const settleWhole = (waiter, text) => {
    const message = JSON.parse(text);
    if (message.error !== undefined) {
      waiter.reject(new HostRpcError(message.error));
    } else if (message.batch !== undefined) {
      waiter.resolve(message.batch);
    } else {
      waiter.resolve(message.result);
    }
  };

  const settle = (text) => {
    const message = JSON.parse(text);
    // Host event(id 없음, ADR-0140 결정 6).
    if (message.event !== undefined && message.id === undefined) {
      for (const handler of listeners.get(message.event) ?? []) {
        handler(message.data);
      }
      return;
    }
    // The Host could not read the id, so any pending call may be the rejected one. End them all rather than wait forever.
    if (message.id === null && message.error !== undefined) {
      const waiters = [...pending.values()];
      pending.clear();
      for (const waiter of waiters) {
        waiter.reject(new HostRpcError(message.error));
      }
      return;
    }
    const waiter = pending.get(message.id);
    if (waiter === undefined) {
      return;
    }
    const chunk = message.chunk;
    if (chunk !== undefined) {
      waiter.chunks ??= new Array(chunk.count);
      waiter.chunks[chunk.index] = chunk.data;
      waiter.received = (waiter.received ?? 0) + 1;
      if (waiter.received === chunk.count) {
        pending.delete(message.id);
        settleWhole(waiter, waiter.chunks.join(""));
      }
      return;
    }
    pending.delete(message.id);
    settleWhole(waiter, text);
  };

  transport.onMessage(settle);

  const send = (body) =>
    new Promise((resolve, reject) => {
      const id = next++;
      const text = JSON.stringify({ stellar_rpc: STELLAR_RPC_VERSION, id, ...body });
      // The Host does not read messages over its limits and cannot say which call it rejected. Reject before sending.
      if (new TextEncoder().encode(text).length > MAX_MESSAGE_BYTES || exceedsJsonLimits(text)) {
        reject(new HostRpcError({ code: "too-large", message: "메시지 크기 상한을 넘습니다" }));
        return;
      }
      pending.set(id, { resolve, reject });
      transport.send(text);
    });

  const call = (method, params) => send({ method, params });
  const batch = (items) => send({ batch: items });
  const on = (event, handler) => {
    if (!EVENTS.includes(event)) {
      throw new TypeError("정의되지 않은 event입니다");
    }
    const set = listeners.get(event) ?? new Set();
    set.add(handler);
    listeners.set(event, set);
    return () => set.delete(handler);
  };
  return bindNamespaces(call, batch, on);
}

function bindNamespaces(call, batch, on) {
  return {
    call,
    batch,
    on,
    host: {
      info: (params) => call("host.info", params),
    },
    document: {
      readSnapshot: (params) => call("document.read_snapshot", params),
      watch: (params) => call("document.watch", params),
      changes: (params) => call("document.changes", params),
    },
    query: {
      treePage: (params) => call("query.tree_page", params),
      node: (params) => call("query.node", params),
      tokens: (params) => call("query.tokens", params),
      components: (params) => call("query.components", params),
    },
    command: {
      apply: (params) => call("command.apply", params),
    },
    git: {
      status: (params) => call("git.status", params),
    },
    file: {
      read: (params) => call("file.read", params),
      write: (params) => call("file.write", params),
      list: (params) => call("file.list", params),
    },
    network: {
      fetch: (params) => call("network.fetch", params),
    },
    session: {
      state: (params) => call("session.state", params),
    },
  };
}
