/* @ts-self-types="./collab.d.ts" */
// Stellar 플러그인 SDK: 협업 session (XXI.6.1, ADR-0140 결정 6).
//
// 협업 provider가 쓰는 Host API(semantic 기준점·변경, command 적용, session 상태 event)를 한 흐름으로 묶습니다.
//
// - start: `document.watch`로 기준점을 잡고 `document.changed`·`session.changed` event를 구독합니다.
// - document.changed가 오면 `document.changes`로 local 변경을 가져와 `onLocalChanges`에 넘깁니다.
// - applyRemote: 먼저 local 변경을 가져와 기준점을 지금 revision에 맞춘 뒤 그 revision으로 `command.apply`합니다.
//   Host는 이 session의 적용을 기준점에 반영하므로 적용한 원격 변경이 local 변경으로 돌아오지 않습니다. `stale`이면 한 번
//   다시 시도합니다.
// - 변경 pull과 적용은 순서대로 하나씩 실행합니다(겹치면 기준점이 꼬임).
//
// 이 module은 원격 전달(service)을 모릅니다. 전달은 provider의 몫입니다(Stellar 공식 service 없음).

function hasChanges(changes) {
  return changes.change_count > 0 || changes.truncated;
}

/** 협업 session을 만듭니다. `client`는 `createHostClient` 결과입니다. */
export function createCollaborationSession(client, handlers = {}) {
  let queue = Promise.resolve();
  let revision = null;
  let started = false;
  const unsubscribe = [];

  const serial = (task) => {
    const run = queue.then(task);
    queue = run.catch(() => {});
    return run;
  };

  const pullNow = async () => {
    const changes = await client.document.changes({});
    revision = changes.revision;
    if (hasChanges(changes)) {
      await handlers.onLocalChanges?.(changes);
    }
    return changes;
  };

  const report = (error) => {
    if (handlers.onError) {
      handlers.onError(error);
    }
  };

  return {
    get revision() {
      return revision;
    },

    async start() {
      if (started) {
        throw new Error("이미 시작한 협업 session입니다");
      }
      started = true;
      const watched = await client.document.watch({});
      revision = watched.revision;
      unsubscribe.push(
        client.on("document.changed", () => {
          serial(pullNow).catch(report);
        }),
      );
      unsubscribe.push(
        client.on("session.changed", (state) => {
          handlers.onSessionState?.(state);
        }),
      );
      const session = await client.session.state({});
      return { revision, session };
    },

    pull() {
      return serial(pullNow);
    },

    applyRemote(document, commands) {
      return serial(async () => {
        for (let attempt = 0; ; attempt++) {
          await pullNow();
          try {
            const applied = await client.command.apply({ base_revision: revision, document, commands });
            revision = applied.revision;
            return applied;
          } catch (error) {
            if (error?.code !== "stale" || attempt >= 1) {
              throw error;
            }
          }
        }
      });
    },

    stop() {
      for (const off of unsubscribe.splice(0)) {
        off();
      }
    },
  };
}
