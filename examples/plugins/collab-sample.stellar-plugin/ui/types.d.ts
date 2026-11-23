// 예제 협업 provider 형식 선언(XXI.6.3). `provider.js`가 JSDoc으로 이 형식을 쓰고 `deno check`가 구현을 검사합니다.
import type { CursorState, HostClient, Id, Json, ViewportState } from "./sdk/stellar-host-api.js";
import type { CollaborationSession } from "./sdk/collab.js";

/** provider 사이 메시지. */
export type RelayMessage =
  | { type: "changes"; from: string; document: Id; commands: Json[] }
  | {
    type: "presence";
    from: string;
    document: Id | null;
    selection: Id[];
    cursor: CursorState | null;
    viewport: ViewportState | null;
  };

/** 원격 전달(예제는 test·BroadcastChannel, 실제 provider는 자기 service). */
export interface Relay {
  send(message: RelayMessage): void;
  onMessage(handler: (message: RelayMessage) => void): void;
}

/** 전송·적용·변환하지 못한 변경 수. */
export interface CollabCounts {
  sent: number;
  applied: number;
  unsupported: number;
}

/** 원격 peer의 presence. */
export interface PeerPresence {
  selection: Id[];
  cursor: CursorState | null;
  viewport: ViewportState | null;
}

/** provider 설정. */
export interface CollabProviderOptions {
  client: HostClient;
  relay: Relay;
  peer: string;
  onStatus?: (type: string, detail: Record<string, unknown>) => void;
}

/** 예제 provider. */
export interface CollabProvider {
  readonly peers: Map<string, PeerPresence>;
  readonly counts: CollabCounts;
  start(): ReturnType<CollaborationSession["start"]>;
  sync(): Promise<void>;
  stop(): void;
}
