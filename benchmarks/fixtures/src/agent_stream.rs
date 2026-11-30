//! 에이전트 출력 스트리밍 부하 harness (XXIX.6.7, ADR-0144 결정 9·10).
//!
//! 구독 CLI 테스트 대역(`stellar-agent-host-test-cli`, XXIX.2.2)을 제품 실행기(`stellar_agent_host::preflight`·
//! `process`)로 실행해 최대 속도로 출력을 흘리고, 그 출력을 제품 수신처(`SessionOutput`: 원문 버퍼 + 디코더 + 채팅
//! 목록)가 받게 합니다. 성능 게이트(`cargo xtask release-streaming-gate`)는 이 부하가 도는 동안 캔버스 인터랙션을
//! 재생하고, UI 스레드가 하는 일([`UiHandle::poll`]: 새 채팅 item·신호·원문 통계 가져오기)과 원문 보기 준비
//! ([`RawViewHandle::prepare`], worker 스레드)를 잽니다.
//!
//! - 출력 내용은 agent-host 디코더 fixture(`crates/agent-host/tests/fixtures/decoder/<id>/normal.jsonl`)를 반복한
//!   것입니다. 공급자 출력 형식을 이 crate가 새로 쓰지 않습니다(디코더는 agent-host 안에만 있음, XXIX.6.6).
//! - 대역 서명 확인은 [`TestDoubleVerifier`]가 정해 둔 결과로 대신합니다(대역은 공급자 서명을 가질 수 없음). 제품
//!   경로의 서명 확인은 agent-host 시험(XXIX.2.3)이 다룹니다.
//! - 시험용 [`StreamLoad::start_in_process`]는 프로세스 없이 같은 수신처에 같은 내용을 최대 속도로 넣습니다.
//! - 수신 정지는 출력을 받는 쪽(reader 스레드가 부르는 sink)에서 잽니다([`ReceptionClock`]). UI poll은 수신처와 같은
//!   lock을 기다리므로, UI 쪽에서 보면 수신이 막힌 동안 관찰자도 함께 막혀 정지를 보지 못합니다.
//! - 같은 측정 구간의 수신처 lock 한 번 점유 최대([`StreamLoad::take_max_lock_hold`])도 냅니다. UI poll 시간 가운데
//!   lock을 누가 잡고 있던 시간과, lock을 얻기까지 기다린 시간·스케줄링 지연을 나눠 보는 관찰입니다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use stellar_agent_host::decoder::DecoderKind;
use stellar_agent_host::output::{RawStats, SessionOutput};
use stellar_agent_host::preflight::{preflight, PreflightInput};
use stellar_agent_host::process::{OutputSink, SessionProcess};
use stellar_agent_host::profile::LaunchProfile;
use stellar_agent_host::raw::{RawStream, DEFAULT_RAW_CAP_BYTES};
use stellar_agent_host::target::{confirm_target, CodeVerifier, SignatureError};
use stellar_local_ipc::code_identity::CodeRule;

/// 대역 launch profile fixture(저장소 root 기준).
pub const PROFILE_FIXTURE: &str =
    "crates/agent-host/tests/fixtures/profiles/test-double-codex.json";

/// 대역 실행 파일 이름(profile의 CLI 이름과 같아야 함).
pub const DOUBLE_NAME: &str = "codex";

/// 대역 version·status probe 절(profile 버전 범위 안).
const PROBES: &str = "[version]\nout codex-cli 0.98.0\\n\n[status]\nexit 0\n";

/// 출력 내용 fixture 디렉터리(저장소 root 기준, 디코더 id 아래 `normal.jsonl`).
pub const BODY_FIXTURE_DIR: &str = "crates/agent-host/tests/fixtures/decoder";

/// 스트리밍 부하 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamConfig {
    /// 원문 버퍼 상한(기본: 제품 기본 8 MiB).
    pub raw_cap: usize,
    /// 반복 단위 크기(bytes). 디코더 fixture를 이 크기 이상으로 이어 붙입니다.
    pub unit_bytes: usize,
    /// 반복 단위를 내보내는 횟수(대역 `outfile` 줄 수).
    pub units: usize,
    /// 대역 쓰기 조각 크기(bytes).
    pub chunk_bytes: usize,
}

impl Default for StreamConfig {
    fn default() -> Self {
        StreamConfig {
            raw_cap: DEFAULT_RAW_CAP_BYTES,
            unit_bytes: 1024 * 1024,
            units: 65_536,
            chunk_bytes: 64 * 1024,
        }
    }
}

/// 대역 서명 확인 대용(결과를 정해 둠).
#[derive(Debug, Default)]
pub struct TestDoubleVerifier;

impl CodeVerifier for TestDoubleVerifier {
    fn verify(&self, _path: &Path, _rule: &CodeRule) -> Result<(), SignatureError> {
        Ok(())
    }
}

/// 이 harness가 쓰는 임시 디렉터리. drop하면 지웁니다.
#[derive(Debug)]
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<TempDir> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let base = std::fs::canonicalize(std::env::temp_dir())?;
        let dir = base.join(format!(
            "stellar-agent-stream-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(TempDir(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 대역 profile을 읽습니다.
pub fn load_profile(repo_root: &Path) -> Result<LaunchProfile, String> {
    let text = std::fs::read_to_string(repo_root.join(PROFILE_FIXTURE))
        .map_err(|e| format!("{PROFILE_FIXTURE}: {e}"))?;
    LaunchProfile::parse(&text).map_err(|e| format!("{PROFILE_FIXTURE}: {e:?}"))
}

/// 반복 단위(디코더 fixture를 `unit_bytes` 이상으로 이어 붙인 것).
pub fn body_unit(
    repo_root: &Path,
    profile: &LaunchProfile,
    unit_bytes: usize,
) -> Result<Vec<u8>, String> {
    let path = repo_root
        .join(BODY_FIXTURE_DIR)
        .join(&profile.decoder.id)
        .join("normal.jsonl");
    let fixture = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if fixture.is_empty() {
        return Err(format!("{}: 비어 있습니다", path.display()));
    }
    let mut unit = Vec::with_capacity(unit_bytes + fixture.len());
    while unit.len() < unit_bytes.max(1) {
        unit.extend_from_slice(&fixture);
        if !fixture.ends_with(b"\n") {
            unit.push(b'\n');
        }
    }
    Ok(unit)
}

/// 수신 진행 시계 상태.
#[derive(Debug, Default)]
struct ReceptionState {
    last: Option<Instant>,
    limit: Duration,
    stalls: u64,
    max_gap: Duration,
}

/// 받은 조각 사이 시간을 잽니다. 조각 하나를 수신처가 처리한 뒤(`on_output` 반환)마다 [`ReceptionClock::mark`]합니다.
///
/// reader 스레드가 수신처 lock을 기다리면 그 조각의 처리 끝이 늦어지고, 그동안 reader는 pipe를 읽지 않아 출력
/// 수신이 멈춥니다. 그래서 연속한 두 조각 처리 끝 사이가 수신 정지 구간입니다.
#[derive(Debug, Default)]
pub struct ReceptionClock {
    state: Mutex<ReceptionState>,
}

/// 측정 구간의 수신 정지 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reception {
    /// 상한을 넘은 무수신 구간 수.
    pub stalls: u64,
    /// 가장 긴 무수신 구간.
    pub max_gap: Duration,
}

impl ReceptionClock {
    fn lock(&self) -> std::sync::MutexGuard<'_, ReceptionState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 조각 하나를 처리했습니다.
    pub fn mark(&self, now: Instant) {
        let mut state = self.lock();
        if let Some(last) = state.last {
            let gap = now.saturating_duration_since(last);
            state.max_gap = state.max_gap.max(gap);
            if gap > state.limit {
                state.stalls += 1;
            }
        }
        state.last = Some(now);
    }

    /// 측정 구간을 시작합니다. `limit`보다 긴 무수신 구간을 정지로 셉니다. 구간 시작 시각을 마지막 수신으로 둡니다.
    pub fn start_window(&self, limit: Duration, now: Instant) {
        let mut state = self.lock();
        state.limit = limit;
        state.stalls = 0;
        state.max_gap = Duration::ZERO;
        state.last = Some(state.last.map_or(now, |last| last.max(now)));
    }

    /// 측정 구간 통계. 출력이 끝나지 않았으면(`closed` 아님) 마지막 수신부터 `now`까지 진행 중인 구간도 셉니다.
    pub fn window(&self, now: Instant, closed: bool) -> Reception {
        let state = self.lock();
        let mut out = Reception {
            stalls: state.stalls,
            max_gap: state.max_gap,
        };
        if let (Some(last), false) = (state.last, closed) {
            let pending = now.saturating_duration_since(last);
            out.max_gap = out.max_gap.max(pending);
            if pending > state.limit {
                out.stalls += 1;
            }
        }
        out
    }
}

/// 제품 수신처 앞에서 조각 처리 끝을 시계에 기록하는 sink.
struct TimedSink {
    output: Arc<SessionOutput>,
    clock: Arc<ReceptionClock>,
}

impl OutputSink for TimedSink {
    fn on_output(&self, stream: RawStream, bytes: &[u8]) {
        self.output.on_output(stream, bytes);
        self.clock.mark(Instant::now());
    }

    fn on_closed(&self, stream: RawStream) {
        self.output.on_closed(stream);
    }
}

fn new_output(profile: &LaunchProfile, raw_cap: usize) -> Result<Arc<SessionOutput>, String> {
    let kind = DecoderKind::resolve(&profile.decoder)
        .ok_or_else(|| format!("알 수 없는 디코더 {}", profile.decoder.id))?;
    Ok(Arc::new(SessionOutput::new(kind, raw_cap)))
}

/// UI 스레드 poll 한 번의 결과(내용 없음, 개수만).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiPoll {
    /// 새로 가져온 채팅 item 수.
    pub new_items: usize,
    /// 가져온 신호 수.
    pub signals: usize,
    /// 원문 버퍼 통계.
    pub raw: RawStats,
    /// stdout·stderr가 모두 끝났는지.
    pub closed: bool,
}

/// UI 스레드가 쓰는 handle. UI는 증분만 가져갑니다(`chat_since`).
#[derive(Debug, Clone)]
pub struct UiHandle {
    output: Arc<SessionOutput>,
    mark: u64,
}

impl UiHandle {
    /// 한 frame의 UI 일: 새 채팅 item, 신호, 원문 통계를 가져옵니다.
    pub fn poll(&mut self) -> UiPoll {
        let (items, mark) = self.output.chat_since(self.mark);
        self.mark = mark;
        let signals = self.output.take_signals().len();
        UiPoll {
            new_items: items.len(),
            signals,
            raw: self.output.raw_stats(),
            closed: self.output.streams_closed(),
        }
    }
}

/// 원문 보기 표시 텍스트를 준비하는 worker handle(ADR-0005 §6: UI 스레드 밖).
#[derive(Debug, Clone)]
pub struct RawViewHandle {
    output: Arc<SessionOutput>,
}

impl RawViewHandle {
    /// 표시 텍스트를 준비하고 그 길이(bytes)를 돌려줍니다.
    pub fn prepare(&self) -> usize {
        self.output.raw_display_text().len()
    }
}

enum Source {
    Process(SessionProcess),
    InProcess {
        stop: Arc<AtomicBool>,
        thread: JoinHandle<()>,
    },
}

/// 실행 중인 스트리밍 부하.
pub struct StreamLoad {
    output: Arc<SessionOutput>,
    clock: Arc<ReceptionClock>,
    source: Source,
    _dir: TempDir,
}

/// 부하 종료 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamEnd {
    /// 멈추라고 할 때까지 출력이 계속되고 있었는지(일찍 끝나면 측정이 부하 밖에서 끝난 것).
    pub alive_at_stop: bool,
    /// 원문 통계.
    pub raw: RawStats,
    /// 멈춘 뒤 디코더 실패 여부(중간에 잘린 마지막 줄 때문일 수 있음, [`StreamLoad::decode_failed`] 참고).
    pub decode_failed: bool,
}

impl StreamLoad {
    /// 테스트 대역을 제품 실행기로 실행합니다. `double`은 빌드된 `stellar-agent-host-test-cli` 경로입니다.
    pub fn start(
        repo_root: &Path,
        double: &Path,
        config: StreamConfig,
    ) -> Result<StreamLoad, String> {
        let profile = load_profile(repo_root)?;
        let dir = TempDir::new().map_err(|e| format!("임시 디렉터리: {e}"))?;
        let unit = body_unit(repo_root, &profile, config.unit_bytes)?;
        let unit_path = dir.0.join("unit.jsonl");
        std::fs::write(&unit_path, &unit).map_err(|e| format!("반복 단위: {e}"))?;
        let bin = dir.0.join("bin");
        let home = dir.0.join("home");
        let scratch = dir.0.join("scratch");
        for d in [&bin, &home, &scratch] {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let exe = bin.join(DOUBLE_NAME);
        std::fs::copy(double, &exe).map_err(|e| format!("대역 복사({}): {e}", double.display()))?;
        let mut scenario = format!("{PROBES}[session]\nchunk {}\n", config.chunk_bytes.max(1));
        for _ in 0..config.units.max(1) {
            scenario.push_str(&format!("outfile {}\n", unit_path.display()));
        }
        scenario.push_str("exit 0\n");
        std::fs::write(bin.join(format!("{DOUBLE_NAME}.scenario")), scenario)
            .map_err(|e| format!("대역 scenario: {e}"))?;
        let target = confirm_target(&exe, &profile.cli).map_err(|e| format!("대상 확인: {e:?}"))?;
        let app_env: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), home.clone().into_os_string()),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("TMPDIR".into(), std::env::temp_dir().into_os_string()),
        ];
        let pass = preflight(PreflightInput {
            profile: &profile,
            target: &target,
            verifier: &TestDoubleVerifier,
            app_env,
            scratch_base: scratch,
        })
        .map_err(|e| format!("실행 전 확인: {e:?}"))?;
        let output = new_output(&profile, config.raw_cap)?;
        let clock = Arc::new(ReceptionClock::default());
        let sink: Arc<dyn OutputSink> = Arc::new(TimedSink {
            output: output.clone(),
            clock: clock.clone(),
        });
        let process = pass
            .launch("streaming gate".into(), None, sink)
            .map_err(|e| format!("실행: {e:?}"))?;
        Ok(StreamLoad {
            output,
            clock,
            source: Source::Process(process),
            _dir: dir,
        })
    }

    /// 프로세스 없이 같은 수신처에 같은 내용을 최대 속도로 넣습니다(시험용, reader 스레드 대신 thread 하나).
    pub fn start_in_process(repo_root: &Path, config: StreamConfig) -> Result<StreamLoad, String> {
        let profile = load_profile(repo_root)?;
        let dir = TempDir::new().map_err(|e| format!("임시 디렉터리: {e}"))?;
        let unit = body_unit(repo_root, &profile, config.unit_bytes)?;
        let output = new_output(&profile, config.raw_cap)?;
        let clock = Arc::new(ReceptionClock::default());
        let stop = Arc::new(AtomicBool::new(false));
        let sink = TimedSink {
            output: output.clone(),
            clock: clock.clone(),
        };
        let flag = stop.clone();
        let chunk = config.chunk_bytes.max(1);
        let units = config.units.max(1);
        let thread = std::thread::spawn(move || {
            'outer: for _ in 0..units {
                for piece in unit.chunks(chunk) {
                    if flag.load(Ordering::Relaxed) {
                        break 'outer;
                    }
                    sink.on_output(RawStream::Stdout, piece);
                }
            }
            sink.on_closed(RawStream::Stdout);
            sink.on_closed(RawStream::Stderr);
        });
        Ok(StreamLoad {
            output,
            clock,
            source: Source::InProcess { stop, thread },
            _dir: dir,
        })
    }

    /// 수신 정지 측정 구간을 시작합니다(`limit`보다 긴 무수신 구간을 정지로 셈). 수신처 lock 점유 최대도 이때부터 셉니다.
    pub fn start_reception_window(&self, limit: Duration) {
        let _ = self.output.take_max_lock_hold();
        self.clock.start_window(limit, Instant::now());
    }

    /// 측정 구간 시작(또는 지난 호출) 뒤 수신처 lock을 한 번에 가장 오래 잡은 시간을 돌려주고 다시 셉니다(reader 수신 처리,
    /// UI poll, 원문 보기 snapshot 모두. lock을 기다린 시간은 들어 있지 않음, `SessionOutput::take_max_lock_hold`).
    pub fn take_max_lock_hold(&self) -> Duration {
        self.output.take_max_lock_hold()
    }

    /// 지금까지 측정 구간의 수신 정지 통계([`ReceptionClock::window`]).
    pub fn reception(&self) -> Reception {
        self.clock
            .window(Instant::now(), self.output.streams_closed())
    }

    /// UI 스레드 handle.
    pub fn ui_handle(&self) -> UiHandle {
        UiHandle {
            output: self.output.clone(),
            mark: 0,
        }
    }

    /// 원문 보기 worker handle.
    pub fn raw_view_handle(&self) -> RawViewHandle {
        RawViewHandle {
            output: self.output.clone(),
        }
    }

    /// 지금 원문 통계.
    pub fn raw_stats(&self) -> RawStats {
        self.output.raw_stats()
    }

    /// 지금까지 디코더가 실패했는지. 멈추면 중간에 잘린 마지막 줄을 디코더가 끝에서 처리해 실패할 수 있으므로,
    /// 측정 판정은 멈추기 전에 이 값을 읽습니다.
    pub fn decode_failed(&self) -> bool {
        self.output.decode_failure().is_some()
    }

    /// 출력이 끝났는지(프로세스 종료 또는 넣기 끝).
    pub fn finished(&self) -> bool {
        match &self.source {
            Source::Process(process) => process.is_finished(),
            Source::InProcess { thread, .. } => thread.is_finished(),
        }
    }

    /// 부하를 멈추고 결과를 돌려줍니다.
    pub fn stop(self) -> StreamEnd {
        let alive_at_stop = !self.finished() && !self.output.streams_closed();
        match self.source {
            Source::Process(process) => {
                process.cancel();
                let _ = process.wait();
            }
            Source::InProcess { stop, thread } => {
                stop.store(true, Ordering::Relaxed);
                let _ = thread.join();
            }
        }
        StreamEnd {
            alive_at_stop,
            raw: self.output.raw_stats(),
            decode_failed: self.output.decode_failure().is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn body_unit_repeats_the_decoder_fixture_and_decodes_without_failure() {
        let root = repo_root();
        let config = StreamConfig {
            raw_cap: 64 * 1024,
            unit_bytes: 32 * 1024,
            units: 8,
            chunk_bytes: 4096,
        };
        let load = StreamLoad::start_in_process(&root, config).unwrap();
        let mut ui = load.ui_handle();
        while !load.finished() {
            std::thread::yield_now();
        }
        let poll = ui.poll();
        assert!(poll.new_items > 0);
        assert!(poll.closed);
        let end = load.stop();
        assert!(
            !end.decode_failed,
            "반복한 fixture도 디코드가 이어져야 합니다"
        );
        assert!(end.raw.len <= end.raw.cap);
        assert!(end.raw.received >= 8 * 32 * 1024);
        assert!(end.raw.dropped > 0);
        assert!(!end.alive_at_stop);
    }

    #[test]
    fn stopping_a_running_load_reports_it_was_alive() {
        let root = repo_root();
        let config = StreamConfig {
            units: 1_000_000,
            ..StreamConfig::default()
        };
        let load = StreamLoad::start_in_process(&root, config).unwrap();
        while load.raw_stats().received == 0 {
            std::thread::yield_now();
        }
        let view = load.raw_view_handle();
        assert!(view.prepare() > 0);
        let end = load.stop();
        assert!(end.alive_at_stop);
        assert!(end.raw.len <= end.raw.cap);
    }

    /// 수신 정지는 조각 처리 끝 사이로 잽니다. 한 구간은 한 번 세고, 진행 중인 구간도 셉니다(끝난 출력은 제외).
    #[test]
    fn reception_clock_counts_gaps_between_processed_chunks() {
        let limit = Duration::from_millis(100);
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let clock = ReceptionClock::default();
        clock.mark(at(0));
        clock.start_window(limit, at(10));
        clock.mark(at(50));
        clock.mark(at(200));
        clock.mark(at(210));
        let r = clock.window(at(220), false);
        assert_eq!(r.stalls, 1, "{r:?}");
        assert_eq!(r.max_gap, Duration::from_millis(150));
        // 마지막 조각 뒤 수신이 막혀 있는 동안도 정지입니다.
        let pending = clock.window(at(400), false);
        assert_eq!(pending.stalls, 2);
        assert_eq!(pending.max_gap, Duration::from_millis(190));
        // 출력이 끝났으면 진행 중 구간을 세지 않습니다.
        assert_eq!(clock.window(at(400), true).stalls, 1);
        // 구간을 다시 시작하면 앞 구간은 세지 않습니다.
        clock.start_window(limit, at(500));
        assert_eq!(
            clock.window(at(550), false),
            Reception {
                stalls: 0,
                max_gap: Duration::from_millis(50),
            }
        );
    }

    /// 원문 보기 준비는 수신처 lock 안에서 snapshot만 만들고 표시 텍스트 변환은 lock 밖에서 합니다. 상한이 찬 부하에서
    /// 원문 보기를 한 번 준비하는 동안의 lock 한 번 점유 최대(reader 디코드 포함)와 reader 쪽 무수신 구간이 같은 내용의
    /// 표시 텍스트 변환 한 번 시간보다 훨씬 짧습니다. 준비가 lock을 잡고 변환하면 두 값이 변환 시간만큼 커집니다(reader가
    /// 그동안 조각을 처리하지 못함).
    ///
    /// 기준은 준비 호출 전체 시간이 아니라 reader를 멈춘 뒤 따로 잰 변환 시간입니다. in-process reader는 조각 사이에 쉬지
    /// 않아 준비 호출이 lock을 얻기까지 수 초를 기다릴 수 있고, 그 대기가 기준에 들어가면 lock 안에서 변환해도 통과합니다.
    #[test]
    fn raw_view_preparation_does_not_hold_the_receiver_lock() {
        let root = repo_root();
        let config = StreamConfig {
            units: 1_000_000,
            ..StreamConfig::default()
        };
        let load = StreamLoad::start_in_process(&root, config).unwrap();
        let output = load.output.clone();
        while load.raw_stats().len < load.raw_stats().cap {
            std::thread::yield_now();
        }
        load.start_reception_window(Duration::from_secs(3600));
        assert!(load.raw_view_handle().prepare() > 0);
        let held = load.take_max_lock_hold();
        let reception = load.reception();
        let _ = load.stop();
        // reader가 멈춘 뒤라 lock 대기 없이 같은 크기(상한)의 내용을 변환합니다.
        let snapshot = output.raw_snapshot();
        assert_eq!(snapshot.len(), output.raw_stats().cap);
        let t0 = Instant::now();
        assert!(snapshot.display_text().len() >= snapshot.len());
        let convert = t0.elapsed();
        assert!(
            held * 2 < convert,
            "lock 점유 최대 {held:?}, 변환 {convert:?}"
        );
        assert!(
            reception.max_gap * 2 < convert,
            "{reception:?}, 변환 {convert:?}"
        );
    }
}
