// Stellar 플러그인 SDK: 협업 session 형식 선언 (XXI.6.1, ADR-0140 결정 6). 실행 코드는 `collab.js`입니다.
import type { ApplyResult, DocumentChanges, HostClient, Id, Json, Revision, SessionState } from "./stellar-host-api.js";

/** 협업 session callback. */
export interface CollaborationHandlers {
  /** 기준점 뒤 local 변경(사람·CLI·MCP·다른 플러그인). 이 session이 적용한 원격 변경은 오지 않습니다. */
  onLocalChanges?(changes: DocumentChanges): void | Promise<void>;
  /** 편집 session 상태 변경(100ms에 한 번 이하, 최신 값). */
  onSessionState?(state: SessionState): void;
  /** event로 시작한 pull의 오류. */
  onError?(error: unknown): void;
}

/** 협업 session. */
export interface CollaborationSession {
  /** 마지막으로 본 프로젝트 revision(시작 전 `null`). */
  readonly revision: Revision | null;
  /** 기준점을 잡고 event를 구독합니다. */
  start(): Promise<{ revision: Revision; session: SessionState }>;
  /** local 변경을 가져옵니다. */
  pull(): Promise<DocumentChanges>;
  /** local 변경을 먼저 가져온 뒤 원격 command를 적용합니다. `stale`이면 한 번 다시 시도합니다. */
  applyRemote(document: Id, commands: Json[]): Promise<ApplyResult>;
  /** event 구독을 끝냅니다. */
  stop(): void;
}

/** 협업 session을 만듭니다. */
export declare function createCollaborationSession(
  client: HostClient,
  handlers?: CollaborationHandlers,
): CollaborationSession;
