/* @ts-self-types="./stellar-host-api.d.ts" */
// 생성 파일입니다. schemas/plugin-host-api.idl.json에서 stellar-plugin-bindgen이 만듭니다(ADR-0097·ADR-0140).
// 손으로 고치지 않습니다.

/** Host API major version. */
export const HOST_API_VERSION = 1;

/** RPC envelope version. */
export const STELLAR_RPC_VERSION = 1;

/** 모든 method(IDL 순). */
export const METHODS = Object.freeze([
  "host.info",
  "document.read_snapshot",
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

/** 요청 id 부여, 응답 대응, batch, 대용량 응답 조각 재조립을 하는 client를 만듭니다. */
export function createHostClient(transport) {
  let next = 1;
  const pending = new Map();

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
      pending.set(id, { resolve, reject });
      transport.send(JSON.stringify({ stellar_rpc: STELLAR_RPC_VERSION, id, ...body }));
    });

  const call = (method, params) => send({ method, params });
  const batch = (items) => send({ batch: items });
  return bindNamespaces(call, batch);
}

function bindNamespaces(call, batch) {
  return {
    call,
    batch,
    host: {
      info: (params) => call("host.info", params),
    },
    document: {
      readSnapshot: (params) => call("document.read_snapshot", params),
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
  };
}
