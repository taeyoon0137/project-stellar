//! 외부 변경 감시 → 창 반영 연결 (UX.4.1 runtime 연결, XIII.4.4, ADR-0083 결정 3).
//!
//! 감시 thread(`stellar-external-watch`) 하나가 열린 프로젝트마다 파일 감시기(macOS FSEvents)와 coalescer
//! (XIII.2.5)를 두고, current pointer가 바뀐 조용한 구간마다 그 프로젝트 창들의 반영 job을 document thread
//! command lane에 보냅니다. 반영 판단(자기 저장 hash 무시, 제스처 뒤 반영, dirty면 stale, 깨진 generation 거부)은
//! [`ProjectWindowSession::sync_external`]이 합니다. 그래서 감시는 "무언가 바뀌었다"만 알리면 되고, coalescer의
//! 자기 저장 기록은 비워 둡니다(자기 저장도 job 하나를 만들지만 hash 비교에서 `Unchanged`).
//!
//! 텍스트 원본(`design/**/*.stellar.yaml`)은 Git 원본이라 그 파일 event([`FileWatchEvent::affects_text_source`])도
//! 반영 job을 만듭니다(V.10.6·V.10.7, ADR-0088). 저장 journal 한 거래의 여러 파일 event는 마지막 event 뒤 조용한
//! 구간([`QUIET`])이 지나면 하나로 보냅니다. 자기 저장도 job 하나를 만들지만 창이 파일 hash로 걸러냅니다.
//!
//! job은 지난 job 뒤 event가 알린 원본 파일 목록(`design/` 기준)을 함께 보냅니다(ADR-0151 결정 4). 창은 디스크가 자기
//! base와 같았던 뒤라면 그 파일만 읽어 확인합니다(자기 저장 뒤 원본 전체를 다시 읽지 않음). 넘침, `design` 폴더 자체나
//! 그 아래 `.stellar.yaml`이 아닌 항목의 event, 감시 시작 직후, job을 보내지 못한 뒤에는 목록을 모르는 것으로 보내고
//! 창은 원본 전체를 읽습니다.
//!
//! 신뢰된 프로젝트는 외부 symlink target 감시 root를 [`ExternalTargetSync::sync`]로 맞춥니다(XIII.4.4). 처음 열 때
//! 한 번, 그 뒤에는 넘침·링크 변화 event에서 다시 맞춥니다. 파일 감시기를 만들 수 없는 플랫폼·상황에서는 같은
//! 주기로 current pointer bytes와 원본 파일 metadata(경로·크기·수정 시각)만 비교합니다.
//!
//! [`FileWatchEvent::affects_text_source`]: stellar_project::watcher::FileWatchEvent::affects_text_source

use super::*;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::Weak;

use stellar_project::watcher::coalesce::{ChangeCoalescer, ExternalChange};
use stellar_project::watcher::own_save::OwnSaveLedger;
use stellar_project::watcher::targets::ExternalTargetSync;
use stellar_storage::generation::current::read_current_pointer;
use stellar_storage::hash::ContentHash;

/// 감시 thread가 event를 모으는 간격.
const POLL: Duration = Duration::from_millis(50);

/// coalescer 조용한 구간(저장 한 번의 여러 파일 event를 하나로 묶음).
const QUIET: Duration = Duration::from_millis(30);

/// 감시 thread 이름.
const THREAD_NAME: &str = "stellar-external-watch";

/// 감시 thread 소유자([`AutosaveClock`] 안).
#[derive(Debug)]
pub(crate) struct ExternalWatch {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ExternalWatch {
    /// 감시 thread를 시작합니다. 만들 수 없으면 `None`(외부 변경은 [`AppRuntime::sync_external_changes`]로만 반영).
    pub(super) fn start(sender: DocumentSender, shared: Arc<AppShared>) -> Option<ExternalWatch> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let weak = Arc::downgrade(&shared);
        drop(shared);
        match std::thread::Builder::new()
            .name(THREAD_NAME.into())
            .spawn(move || supervise(&flag, &sender, &weak))
        {
            Ok(thread) => Some(ExternalWatch {
                stop,
                thread: Some(thread),
            }),
            Err(error) => {
                eprintln!("Stellar external watch: {error}");
                None
            }
        }
    }

    /// 감시를 멈추고 thread가 끝날 때까지 기다립니다(최대 한 poll 간격).
    pub(super) fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 프로젝트 하나의 감시 상태.
struct ProjectWatch {
    root: std::path::PathBuf,
    /// Trust state when watching started. It decides whether external targets are watched.
    trust: TrustStatus,
    #[cfg(target_os = "macos")]
    watcher: Option<stellar_project::watcher::fsevents::FsEventsWatcher>,
    #[cfg(target_os = "macos")]
    resolver: Option<stellar_project::path_resolver::PathResolver>,
    coalescer: ChangeCoalescer,
    ledger: OwnSaveLedger,
    targets: ExternalTargetSync,
    /// 감시기가 없을 때 비교하는 마지막 current pointer.
    last_pointer: Option<ContentHash>,
    /// 감시기가 없을 때 비교하는 마지막 원본 metadata 지문.
    last_source: Option<ContentHash>,
    /// 아직 보내지 않은 원본 event의 마지막 시각.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    source_pending: Option<Duration>,
    /// 감시를 시작하기 전(창을 연 뒤 감시가 붙기까지)의 변화를 놓치지 않도록 첫 poll에서 한 번 반영합니다.
    initial: bool,
    /// 지난 job 뒤 event가 알린 원본 파일(`design/` 기준). `None`이면 목록을 모릅니다(창이 원본 전체를 읽음).
    hint: Option<std::collections::BTreeSet<String>>,
}

/// event 하나를 원본 파일 목록에 더합니다. 정확한 파일을 알 수 없는 event면 목록을 모르는 것(`None`)으로 바꿉니다.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn note_source_event(
    hint: &mut Option<std::collections::BTreeSet<String>>,
    event: &stellar_project::watcher::FileWatchEvent,
) {
    use stellar_project::watcher::FileWatchEvent;
    if matches!(event, FileWatchEvent::Overflow(_)) {
        *hint = None;
        return;
    }
    let design = stellar_project::document_io::session::DESIGN_DIR;
    for path in event.paths() {
        if !path.root().is_project() {
            continue;
        }
        let relative = path.relative();
        if relative == design {
            *hint = None;
            return;
        }
        let Some(rest) = relative
            .strip_prefix(design)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            continue;
        };
        if !rest.ends_with(".stellar.yaml") {
            // 폴더 이동 등은 안의 파일을 하나씩 알리지 않을 수 있습니다.
            *hint = None;
            return;
        }
        if let Some(paths) = hint.as_mut() {
            paths.insert(rest.to_owned());
        }
    }
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

impl ProjectWatch {
    fn start(summary: &ProjectSummary) -> ProjectWatch {
        let root = summary.canonical_root.clone();
        let pointer = read_current_pointer(&root).ok();
        #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
        let mut watch = ProjectWatch {
            #[cfg(target_os = "macos")]
            watcher: stellar_project::watcher::fsevents::FsEventsWatcher::start(&root, &[]).ok(),
            #[cfg(target_os = "macos")]
            resolver: stellar_project::identity::ProjectIdentity::new(summary.project_id, &root)
                .ok()
                .map(|identity| {
                    stellar_project::path_resolver::PathResolver::for_project(
                        &identity,
                        summary.trust,
                    )
                }),
            coalescer: ChangeCoalescer::new(&root, summary.project_id, pointer, nanos(QUIET)),
            ledger: OwnSaveLedger::new(),
            targets: ExternalTargetSync::new(),
            last_pointer: pointer,
            last_source: source_fingerprint(&root),
            source_pending: None,
            initial: true,
            hint: None,
            trust: summary.trust,
            root,
        };
        #[cfg(target_os = "macos")]
        watch.resync_targets();
        watch
    }

    /// 외부 symlink target 감시 root를 맞춥니다(XIII.4.4). 비신뢰 프로젝트는 비어 있습니다.
    #[cfg(target_os = "macos")]
    fn resync_targets(&mut self) {
        if let (Some(watcher), Some(resolver)) = (self.watcher.as_mut(), self.resolver.as_ref()) {
            if let Err(error) = self.targets.sync(watcher, resolver) {
                eprintln!("Stellar external watch targets: {error}");
            }
        }
    }

    /// 쌓인 event를 처리하고, 창에 반영할 변화가 있으면 `true`입니다. 보낼 job의 원본 파일 목록은 [`Self::take_hint`]가
    /// 돌려줍니다.
    fn poll(&mut self, now: Duration) -> bool {
        let initial = std::mem::take(&mut self.initial);
        #[cfg(target_os = "macos")]
        if let Some(watcher) = self.watcher.as_mut() {
            use stellar_project::watcher::ProjectFileWatcher;
            let events = watcher.drain();
            if !events.is_empty() {
                let resync = self.targets.needs_resync(&events, watcher.roots());
                for event in &events {
                    note_source_event(&mut self.hint, event);
                }
                if events.iter().any(|event| event.affects_text_source()) {
                    self.source_pending = Some(now);
                }
                self.coalescer.push(&events, nanos(now));
                if resync {
                    self.resync_targets();
                }
            }
            let changed = self
                .coalescer
                .poll(nanos(now), &self.ledger)
                .iter()
                .any(|change| !matches!(change, ExternalChange::Files { .. }));
            let source = self
                .source_pending
                .is_some_and(|last| now.saturating_sub(last) >= QUIET);
            if source {
                self.source_pending = None;
            }
            if initial {
                self.hint = None;
            }
            return changed || source || initial;
        }
        // 감시기가 없으면 바뀐 파일을 모르므로 job은 언제나 목록을 모르는 것으로 보냅니다.
        self.hint = None;
        let pointer = read_current_pointer(&self.root).ok();
        let source = source_fingerprint(&self.root);
        if pointer != self.last_pointer || source != self.last_source {
            self.last_pointer = pointer;
            self.last_source = source;
            return true;
        }
        initial
    }
}

impl ProjectWatch {
    /// 보낼 job의 원본 파일 목록을 꺼내고, 다음 목록을 빈 목록으로 시작합니다.
    fn take_hint(&mut self) -> Option<std::collections::BTreeSet<String>> {
        self.hint.replace(std::collections::BTreeSet::new())
    }

    /// job을 보내지 못했으면 다음 job이 목록을 모르는 것으로 보냅니다(이번 목록을 잃지 않게).
    fn lost_hint(&mut self) {
        self.hint = None;
    }
}

/// 감시기가 없을 때의 원본 변화 지문: `design/` 아래 `.stellar.yaml`의 경로·크기·수정 시각. 내용은 읽지 않습니다.
/// 폴더가 없으면 `None`입니다.
fn source_fingerprint(root: &std::path::Path) -> Option<ContentHash> {
    fn walk(dir: &std::path::Path, out: &mut Vec<u8>, budget: &mut usize) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if meta.is_dir() {
                walk(&path, out, budget);
            } else if path.to_string_lossy().ends_with(".stellar.yaml") {
                out.extend_from_slice(path.to_string_lossy().as_bytes());
                out.extend_from_slice(&meta.len().to_le_bytes());
                if let Ok(modified) = meta.modified() {
                    if let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH) {
                        out.extend_from_slice(&since.as_nanos().to_le_bytes());
                    }
                }
            }
        }
    }
    let design = root.join(stellar_project::document_io::session::DESIGN_DIR);
    if !design.is_dir() {
        return None;
    }
    let mut out = Vec::new();
    // 원본 파일 수 상한(4,096)보다 넉넉한 항목 수만 봅니다.
    let mut budget = 16_384;
    walk(&design, &mut out, &mut budget);
    Some(ContentHash::compute(&out))
}

fn supervise(stop: &AtomicBool, sender: &DocumentSender, shared: &Weak<AppShared>) {
    let origin = Instant::now();
    let mut watches: BTreeMap<ProjectSessionId, ProjectWatch> = BTreeMap::new();
    while !stop.load(Ordering::SeqCst) {
        let Some(app) = shared.upgrade() else {
            return;
        };
        let state = app.current_state();
        // Restart watching when trust changes. External symlink targets are watched only in trusted projects.
        watches.retain(|project, watch| {
            state
                .project(*project)
                .is_some_and(|summary| summary.trust == watch.trust)
        });
        for summary in &state.projects {
            if let std::collections::btree_map::Entry::Vacant(slot) = watches.entry(summary.project)
            {
                slot.insert(ProjectWatch::start(summary));
                #[cfg(test)]
                app.external_watch_started.fetch_add(1, Ordering::SeqCst);
            }
        }
        let now = origin.elapsed();
        let due: Vec<ProjectSessionId> = watches
            .iter_mut()
            .filter_map(|(project, watch)| watch.poll(now).then_some(*project))
            .collect();
        for project in due {
            let job_shared = Arc::clone(&app);
            let Some(watch) = watches.get_mut(&project) else {
                continue;
            };
            let hint = watch.take_hint();
            // 반영은 편집 command와 같은 lane에서 순서대로 합니다. 대기열이 차면 다음 변화가 다시 알립니다(그 job은
            // 목록을 모르는 것으로 보내 원본 전체를 읽게 함).
            let submitted = sender.try_submit(
                SubmitOptions::command(),
                move |ctx: &mut DocumentContext| {
                    sync_project_hinted(ctx, &job_shared, project, hint.as_ref())
                },
            );
            if submitted.is_err() {
                watch.lost_hint();
            }
        }
        drop(app);
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::note_source_event;
    use stellar_project::watcher::event::{OverflowReason, WatchPath};
    use stellar_project::watcher::FileWatchEvent;

    fn path(relative: &str) -> WatchPath {
        WatchPath::project(relative).unwrap()
    }

    #[test]
    fn source_events_name_design_files_and_unknown_events_drop_the_list() {
        let mut hint = Some(std::collections::BTreeSet::new());
        note_source_event(
            &mut hint,
            &FileWatchEvent::Modified(path("design/pages/p/v.stellar.yaml")),
        );
        note_source_event(
            &mut hint,
            &FileWatchEvent::Created(path(".stellar/cache/chunks/current")),
        );
        note_source_event(
            &mut hint,
            &FileWatchEvent::Renamed {
                from: path("design/a.stellar.yaml"),
                to: path("design/b.stellar.yaml"),
            },
        );
        assert_eq!(
            hint.as_ref()
                .unwrap()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["a.stellar.yaml", "b.stellar.yaml", "pages/p/v.stellar.yaml"]
        );
        // 폴더 event와 넘침은 바뀐 파일을 모두 알리지 않을 수 있습니다.
        let mut folder = hint.clone();
        note_source_event(
            &mut folder,
            &FileWatchEvent::Removed(path("design/pages/p")),
        );
        assert_eq!(folder, None);
        let mut whole = hint.clone();
        note_source_event(&mut whole, &FileWatchEvent::Modified(path("design")));
        assert_eq!(whole, None);
        note_source_event(&mut hint, &FileWatchEvent::Overflow(OverflowReason::ALL[0]));
        assert_eq!(hint, None);
        // 모르는 목록은 그 뒤 event가 와도 모르는 채로 남습니다.
        note_source_event(
            &mut hint,
            &FileWatchEvent::Modified(path("design/document.stellar.yaml")),
        );
        assert_eq!(hint, None);
    }
}
