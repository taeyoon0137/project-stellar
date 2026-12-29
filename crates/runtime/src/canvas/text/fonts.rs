//! canvas Text가 쓰는 글꼴 face를 document thread 밖에서 읽습니다(ADR-0067 §5).
//!
//! - 기본 chain: 문서가 family를 정하지 않았거나(CSS initial) 정한 face를 하나도 쓸 수 없을 때 쓰는 플랫폼 글꼴
//!   목록입니다. 프로세스에서 한 번만 읽고 문서에는 쓰지 않습니다.
//! - project face: 문서 style 표에 등록된 project 글꼴입니다. 처음 필요할 때 loader thread에 요청하고, 읽는 동안에는
//!   기본 chain으로 대체해 그립니다. 다 읽으면 `notify`가 창 scene을 다시 게시합니다.
//! - 해석 위치(ADR-0160): project face bytes는 프로젝트의 격리 정책(사용자 설정 × 프로젝트 신뢰,
//!   [`stellar_ops::parser_isolation`])에 따라 먼저 worker process에서 검사하고, 통과한 bytes만 앱 process가 엽니다.
//!   검사가 실패하면(worker 없음·crash·시간·메모리 상한 포함) 그 face는 읽지 못한 face이고 기본 chain으로 그립니다.
//!   기본 chain은 OS가 설치한 글꼴이라 프로젝트 내용이 아니므로 앱 안에서 엽니다.
//! - 정책이 바뀌면(앱에서 프로젝트 신뢰를 승인·철회) [`FaceLoader::forget_root`]가 그 root에서 읽은 결과(읽지 못한 face
//!   포함)를 버리고 `notify`로 창 scene을 다시 게시합니다. 버린 것이 있으면 버림 횟수([`FaceLoader::forgets`])가 올라,
//!   창마다 오래 사는 글꼴 cache(`FontCache`)도 받아 둔 face를 버리고 loader에서 다시 받습니다. 그래서 다음 그리기가 새
//!   정책으로 다시 읽습니다(ADR-0160 개정).
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, OnceLock, PoisonError, Weak,
    },
};
use stellar_core_types::font::{FontFaceRef, FontFileHash, FontSource};
use stellar_document::text_styles::DocumentTextStyles;
use stellar_ops::parser_isolation::{root_parser_isolation, ParserFontCheck, ParserIsolation};
use stellar_text::{registry::FontFaceKey, shaping::FontFace};

/// macOS 기본 chain(PostScript 이름, 순서대로 시도). Latin, 한글, 일본어 가나·한자를 덮습니다.
#[cfg(target_os = "macos")]
const DEFAULT_CHAIN: [&str; 3] = ["Helvetica", "AppleGothic", "HiraginoSans-W3"];

/// 기본 chain 파일 하나의 상한. 이보다 큰 파일은 건너뜁니다.
const MAX_DEFAULT_FILE_BYTES: u64 = 64 * 1024 * 1024;

static DEFAULT_FACES: OnceLock<Vec<(FontFaceRef, FontFace)>> = OnceLock::new();

/// project 루트, face, 그 face를 등록한 글꼴·asset record. record가 바뀌면 다시 검증해 읽습니다.
type Key = (PathBuf, FontFaceKey, Vec<u8>, Vec<u8>);

struct Job {
    key: Key,
    styles: DocumentTextStyles,
    face: FontFaceRef,
}

/// loader thread가 받는 일. 순서대로 처리하므로 [`Request::Forget`] 앞에 받은 읽기 결과도 함께 버립니다.
enum Request {
    Load(Box<Job>),
    /// 이 root에서 읽은 결과를 버립니다.
    Forget(PathBuf),
}

#[derive(Default)]
struct State {
    loaded: HashMap<Key, Option<FontFace>>,
    revision: Option<u64>,
    pending: HashSet<Key>,
}

/// project 루트의 parser 격리 정책(ADR-0160). 제품 loader는 [`root_parser_isolation`]입니다.
pub(crate) type ParserPolicy = Arc<dyn Fn(&Path) -> ParserIsolation + Send + Sync>;

/// 창들이 함께 쓰는 face loader. `inline`은 호출한 thread에서 바로 읽습니다(테스트 전용).
pub(crate) struct FaceLoader {
    jobs: Option<Mutex<mpsc::Sender<Request>>>,
    state: Mutex<State>,
    parsers: ParserPolicy,
    /// 읽은 결과를 버린 횟수([`Self::forgets`]).
    forgets: AtomicU64,
}

impl std::fmt::Debug for FaceLoader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FaceLoader")
            .field("background", &self.jobs.is_some())
            .finish_non_exhaustive()
    }
}

impl FaceLoader {
    /// loader thread를 시작합니다. 먼저 기본 chain을 읽고, 이후 project face 요청을 처리합니다. 새 face를 읽을
    /// 때마다 `notify`를 부릅니다. thread를 만들 수 없으면 요청한 thread에서 읽는 loader를 돌려줍니다. project face의
    /// 해석 위치는 사용자 설정과 프로젝트 신뢰로 정합니다([`root_parser_isolation`]).
    pub(crate) fn spawn(notify: impl Fn() + Send + 'static) -> Arc<FaceLoader> {
        FaceLoader::spawn_with(notify, Arc::new(root_parser_isolation))
    }

    /// [`FaceLoader::spawn`]에 project face 해석 위치 정책을 직접 넘긴 버전.
    pub(crate) fn spawn_with(
        notify: impl Fn() + Send + 'static,
        parsers: ParserPolicy,
    ) -> Arc<FaceLoader> {
        let (tx, rx) = mpsc::channel::<Request>();
        let loader = Arc::new(FaceLoader {
            jobs: Some(Mutex::new(tx)),
            state: Mutex::default(),
            parsers: Arc::clone(&parsers),
            forgets: AtomicU64::new(0),
        });
        let weak: Weak<FaceLoader> = Arc::downgrade(&loader);
        let spawned = std::thread::Builder::new()
            .name("stellar-font-loader".into())
            .spawn(move || {
                default_faces();
                if let Some(loader) = weak.upgrade() {
                    loader
                        .state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .revision = None;
                }
                notify();
                while let Ok(request) = rx.recv() {
                    let job = match request {
                        Request::Load(job) => *job,
                        Request::Forget(root) => {
                            let Some(loader) = weak.upgrade() else { return };
                            let forgot = loader.forget_loaded(&root);
                            drop(loader);
                            if forgot {
                                notify();
                            }
                            continue;
                        }
                    };
                    let face = load_project(&job, &parsers);
                    let Some(loader) = weak.upgrade() else { return };
                    let mut state = loader.state.lock().unwrap_or_else(PoisonError::into_inner);
                    state.pending.remove(&job.key);
                    state.loaded.insert(job.key, face);
                    state.revision = None;
                    drop(state);
                    drop(loader);
                    notify();
                }
            });
        if spawned.is_err() {
            // 이 loader는 요청한 thread에서 읽습니다. 해석 위치 정책은 그대로 씁니다.
            return Self::blocking(Arc::clone(&loader.parsers));
        }
        loader
    }

    /// Use the application's parsing policy on an offline worker without an event loop.
    pub(crate) fn offline() -> Arc<FaceLoader> {
        Self::blocking(Arc::new(root_parser_isolation))
    }

    fn blocking(parsers: ParserPolicy) -> Arc<FaceLoader> {
        Arc::new(FaceLoader {
            jobs: None,
            state: Mutex::default(),
            parsers,
            forgets: AtomicU64::new(0),
        })
    }

    /// 요청한 thread에서 바로 읽는 loader(테스트 전용). project face는 앱 안에서 엽니다.
    #[cfg(test)]
    pub(crate) fn inline() -> Arc<FaceLoader> {
        FaceLoader::inline_with(Arc::new(|_: &Path| ParserIsolation::InProcess))
    }

    /// [`FaceLoader::inline`]에 project face 해석 위치 정책을 직접 넘긴 버전(테스트 전용).
    #[cfg(test)]
    pub(crate) fn inline_with(parsers: ParserPolicy) -> Arc<FaceLoader> {
        Arc::new(FaceLoader {
            jobs: None,
            state: Mutex::default(),
            parsers,
            forgets: AtomicU64::new(0),
        })
    }

    fn background(&self) -> bool {
        self.jobs.is_some()
    }

    /// `root`에서 읽은 project face 결과(읽지 못한 face 포함)를 버립니다(ADR-0160 개정). 프로젝트 신뢰를 바꾸면 해석
    /// 위치 정책이 바뀌므로, 다음 요청이 새 정책으로 다시 읽게 합니다. background loader는 받은 순서대로 처리하고(앞서
    /// 접수한 읽기의 결과도 버림) 버린 것이 있으면 `notify`로 창 scene을 다시 게시하게 합니다.
    pub(crate) fn forget_root(&self, root: &Path) {
        match &self.jobs {
            Some(jobs) => {
                let sent = jobs
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .send(Request::Forget(root.to_owned()));
                // loader thread가 끝났으면 이 자리에서 버립니다(다시 게시할 thread가 없음).
                if sent.is_err() {
                    self.forget_loaded(root);
                }
            }
            None => {
                self.forget_loaded(root);
            }
        }
    }

    /// `root`의 읽은 결과를 버리고 버린 것이 있었는지 돌려줍니다. 버렸으면 버림 횟수를 올립니다.
    fn forget_loaded(&self, root: &Path) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let before = state.loaded.len();
        state.loaded.retain(|key, _| key.0 != root);
        let forgot = state.loaded.len() != before;
        if forgot {
            // 결과를 버린 뒤(같은 lock 안) 올립니다. 새 값을 본 창 cache가 다시 받을 때는 버린 결과가 없습니다.
            self.forgets.fetch_add(1, Ordering::SeqCst);
            state.revision = None;
        }
        forgot
    }

    /// 읽은 결과를 버린 횟수(ADR-0160 개정). 창 글꼴 cache(`FontCache`)의 face는 모두 이 loader의 결과에서 오므로, 이
    /// 값이 받을 때와 다르면 정책이 바뀌어 버린 결과의 face일 수 있습니다. 창 cache는 그때 받아 둔 face를 모두 버립니다.
    pub(crate) fn forgets(&self) -> u64 {
        self.forgets.load(Ordering::SeqCst)
    }

    /// Distinguish both the set of loaded faces and the loader serving this
    /// document. Resolve once per layout pass, outside individual measurements.
    pub(crate) fn revision(&self) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *state
            .revision
            .get_or_insert_with(|| NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// 읽은 기본 chain. background loader가 아직 읽는 중이면 `None`입니다.
    pub(crate) fn defaults(&self) -> Option<&'static [(FontFaceRef, FontFace)]> {
        if self.background() {
            DEFAULT_FACES.get().map(Vec::as_slice)
        } else {
            Some(default_faces())
        }
    }

    /// style 표에 등록된 project face. 처음이면 loader에 요청하고 `None`을 돌려줍니다. 읽기에 실패한 face도
    /// `None`입니다.
    pub(crate) fn project_face(
        &self,
        root: &Path,
        styles: &DocumentTextStyles,
        face: &FontFaceRef,
    ) -> Option<FontFace> {
        let entry = styles.fonts.get(&face.file_hash())?;
        let key = (
            root.to_owned(),
            FontFaceKey::from(face),
            entry.font_record.clone(),
            entry.asset_record.clone(),
        );
        let job = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(loaded) = state.loaded.get(&key) {
                return loaded.clone();
            }
            if !state.pending.insert(key.clone()) {
                return None;
            }
            // 필요한 글꼴 record 하나만 넘깁니다. 같은 hash면 bytes도 같습니다.
            let mut subset = DocumentTextStyles::default();
            subset.fonts.insert(face.file_hash(), entry.clone());
            Job {
                key,
                styles: subset,
                face: face.clone(),
            }
        };
        match &self.jobs {
            Some(jobs) => {
                let sent = jobs
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .send(Request::Load(Box::new(job)));
                if let Err(mpsc::SendError(Request::Load(job))) = sent {
                    let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                    state.pending.remove(&job.key);
                    state.loaded.insert(job.key, None);
                }
                None
            }
            None => {
                let face = load_project(&job, &self.parsers);
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.pending.remove(&job.key);
                state.loaded.insert(job.key, face.clone());
                state.revision = None;
                face
            }
        }
    }
}

/// project face를 정책에 따라 검사한 뒤 엽니다. 검사·열기 실패는 읽지 못한 face(`None`)입니다.
fn load_project(job: &Job, parsers: &ParserPolicy) -> Option<FontFace> {
    let root = &job.key.0;
    let check = ParserFontCheck::new(parsers(root));
    stellar_project::fonts::document::load_document_face(root, &job.styles, &job.face, &check).ok()
}

/// 기본 chain을 한 번만 읽습니다. 다른 thread가 읽는 중이면 끝날 때까지 기다립니다.
fn default_faces() -> &'static [(FontFaceRef, FontFace)] {
    DEFAULT_FACES.get_or_init(load_default_faces)
}

#[cfg(target_os = "macos")]
fn load_default_faces() -> Vec<(FontFaceRef, FontFace)> {
    let locator = stellar_project::fonts::system_macos::CoreTextFontLocator::new();
    DEFAULT_CHAIN
        .iter()
        .filter_map(|name| {
            let path = locator.locate_postscript_name(name)?;
            load_system_face(&path, name)
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn load_default_faces() -> Vec<(FontFaceRef, FontFace)> {
    Vec::new()
}

/// 파일을 한 번 읽어 hash·face index·shaping face를 같은 bytes에서 구합니다.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn load_system_face(path: &Path, postscript: &str) -> Option<(FontFaceRef, FontFace)> {
    if std::fs::metadata(path).ok()?.len() > MAX_DEFAULT_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let info = stellar_project::fonts::sfnt::read_font_file(
        &mut std::io::Cursor::new(&bytes),
        bytes.len() as u64,
    )
    .ok()?;
    let index = info
        .faces
        .iter()
        .position(|f| f.names.postscript() == Some(postscript))?;
    let index = u32::try_from(index).ok()?;
    let hash = stellar_storage::hash::ContentHash::compute(&bytes);
    let reference = FontFaceRef::new(
        FontSource::System,
        FontFileHash::from_sha256_digest(*hash.digest()),
        index,
        Vec::new(),
    );
    let face = FontFace::from_bytes(bytes, index).ok()?;
    Some((reference, face))
}
