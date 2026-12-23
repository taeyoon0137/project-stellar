//! backend 오류 분류와 복구 정책 (XI.5.4).
//!
//! [`BackendErrorKind`]마다 **기본 복구 방법**([`Recovery`])과 복구 가능 여부, 안정 숫자 코드를
//! 고정합니다. [`RecoveryTracker`]는 같은 오류가 연달아 날 때 복구 단계를 올려(escalation) 무한 재시도
//! loop를 막습니다. 어떤 오류도 앱 crash로 이어지지 않으며, 복구 불가 오류는 renderer를 비활성화하고
//! 오류 event로 보고합니다(아키텍처 §39: 렌더러 오류 코드만 진단에 남김).
//!
//! | 종류 | 기본 복구 | 복구 가능 | 연속 발생 시 |
//! |---|---|---|---|
//! | `Timeout` | 다음 frame 재시도 | 예 | 3회 연속이면 surface 재구성 |
//! | `SurfaceLost` | surface 재구성 | 예 | 2회 연속이면 device 재생성 |
//! | `OutOfDeviceMemory`·`OutOfHostMemory` | cache purge 후 **한 번만** 재시도 | 예 | 재시도도 실패하면 frame skip |
//! | `DeviceLost`·`Internal` | device 재생성 | 예 | 3회 연속이면 비활성화 |
//! | `InvalidUsage` | frame skip + 보고 | 예 | (재시도 무의미, 단계 없음) |
//! | `Unsupported`·`PipelineCreation` | 비활성화 + 보고 | 아니요 | — |
//!
//! "연속"은 그 사이 성공한 frame([`RecoveryTracker::frame_succeeded`])이 없다는 뜻입니다.

use crate::backend::{BackendError, BackendErrorKind};

/// 오류 종류별 기본 복구 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Recovery {
    /// 다음 frame에서 그대로 다시 시도합니다(일시적 오류).
    RetryNextFrame,
    /// surface를 다시 구성(`resize`)하고 계속합니다.
    ReconfigureSurface,
    /// 재생성 가능한 cache(tessellation·mipmap·glyph page)를 비우고 실패한 작업을 한 번만 다시 합니다.
    PurgeCachesAndRetryOnce,
    /// device를 다시 만들고(`init`) 모든 GPU resource를 다시 올립니다.
    RecreateDevice,
    /// 이 frame을 버리고 진단을 남깁니다(공통 계층 버그, 재시도 무의미).
    SkipFrameAndReport,
    /// renderer를 비활성화하고 오류 event를 냅니다(앱은 계속 동작).
    Disable,
}

/// 연속 timeout 몇 번째에 surface를 재구성할지.
pub const TIMEOUT_ESCALATION: u32 = 3;

/// 연속 surface lost 몇 번째에 device를 재생성할지.
pub const SURFACE_LOST_ESCALATION: u32 = 2;

/// 연속 device 재생성 시도 상한. 넘으면 비활성화합니다.
pub const MAX_DEVICE_RECREATIONS: u32 = 3;

impl BackendErrorKind {
    /// 정의된 모든 종류(안정 순서).
    pub const ALL: [BackendErrorKind; 9] = [
        BackendErrorKind::InvalidUsage,
        BackendErrorKind::Unsupported,
        BackendErrorKind::DeviceLost,
        BackendErrorKind::OutOfDeviceMemory,
        BackendErrorKind::OutOfHostMemory,
        BackendErrorKind::SurfaceLost,
        BackendErrorKind::Timeout,
        BackendErrorKind::PipelineCreation,
        BackendErrorKind::Internal,
    ];

    /// 기본 복구 방법(모듈 문서 표).
    pub const fn recovery(self) -> Recovery {
        match self {
            BackendErrorKind::Timeout => Recovery::RetryNextFrame,
            BackendErrorKind::SurfaceLost => Recovery::ReconfigureSurface,
            BackendErrorKind::OutOfDeviceMemory | BackendErrorKind::OutOfHostMemory => {
                Recovery::PurgeCachesAndRetryOnce
            }
            BackendErrorKind::DeviceLost | BackendErrorKind::Internal => Recovery::RecreateDevice,
            BackendErrorKind::InvalidUsage => Recovery::SkipFrameAndReport,
            BackendErrorKind::Unsupported | BackendErrorKind::PipelineCreation => Recovery::Disable,
        }
    }

    /// 자동 복구로 렌더링을 이어 갈 수 있으면 참입니다.
    pub const fn is_recoverable(self) -> bool {
        !matches!(self.recovery(), Recovery::Disable)
    }

    /// 진단·telemetry용 안정 렌더러 오류 코드(값을 바꾸거나 재사용하지 않음).
    pub const fn code(self) -> u32 {
        match self {
            BackendErrorKind::InvalidUsage => 0x0B01,
            BackendErrorKind::Unsupported => 0x0B02,
            BackendErrorKind::DeviceLost => 0x0B03,
            BackendErrorKind::OutOfDeviceMemory => 0x0B04,
            BackendErrorKind::OutOfHostMemory => 0x0B05,
            BackendErrorKind::SurfaceLost => 0x0B06,
            BackendErrorKind::Timeout => 0x0B07,
            BackendErrorKind::PipelineCreation => 0x0B08,
            BackendErrorKind::Internal => 0x0B09,
        }
    }

    /// 안정 코드에서 종류를 찾습니다.
    pub fn from_code(code: u32) -> Option<BackendErrorKind> {
        BackendErrorKind::ALL
            .into_iter()
            .find(|kind| kind.code() == code)
    }

    /// 구조화 오류(II.3.1 `ErrorCode`)의 숫자 분류. 렌더러 오류는 사용자 입력 문제가 아니므로 모두
    /// `ErrorCode::Internal`(1)이며, 세부 종류는 [`BackendErrorKind::code`]를 개발자 context에
    /// 담습니다.
    pub const fn core_error_code(self) -> u32 {
        1
    }

    /// 사용자에게 보여 줄 메시지(내용·경로 없음).
    pub const fn user_message(self) -> &'static str {
        match self {
            BackendErrorKind::DeviceLost | BackendErrorKind::Internal => {
                "그래픽 장치를 다시 연결하는 중입니다."
            }
            BackendErrorKind::OutOfDeviceMemory | BackendErrorKind::OutOfHostMemory => {
                "메모리가 부족해 일부 화면을 다시 그리는 중입니다."
            }
            BackendErrorKind::SurfaceLost | BackendErrorKind::Timeout => {
                "화면을 다시 그리는 중입니다."
            }
            BackendErrorKind::InvalidUsage => "화면 갱신 중 오류가 발생했습니다.",
            BackendErrorKind::Unsupported | BackendErrorKind::PipelineCreation => {
                "이 그래픽 장치에서는 캔버스를 표시할 수 없습니다."
            }
        }
    }
}

impl BackendError {
    /// 기본 복구 방법.
    pub const fn recovery(&self) -> Recovery {
        self.kind().recovery()
    }

    /// 자동 복구 가능 여부.
    pub const fn is_recoverable(&self) -> bool {
        self.kind().is_recoverable()
    }
}

/// tracker가 결정한 이번 오류의 조치.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecoveryAction {
    /// 아무것도 바꾸지 않고 다음 frame을 그립니다.
    RetryNextFrame,
    /// `resize`로 surface를 재구성한 뒤 다음 frame을 그립니다.
    ReconfigureSurface,
    /// cache를 비우고 실패한 작업을 지금 한 번 더 합니다.
    PurgeCachesAndRetry,
    /// 이 frame을 버립니다(다음 frame은 정상 진행).
    SkipFrame,
    /// `init`으로 device를 재생성하고 resource를 다시 올립니다.
    RecreateDevice,
    /// renderer를 비활성화합니다.
    Disable,
}

/// 연속 오류를 세어 복구 단계를 올리는 tracker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RecoveryTracker {
    timeouts: u32,
    surface_losses: u32,
    device_recreations: u32,
    memory_retry_pending: bool,
    disabled: bool,
}

impl RecoveryTracker {
    /// 오류 이력이 없는 tracker.
    pub const fn new() -> RecoveryTracker {
        RecoveryTracker {
            timeouts: 0,
            surface_losses: 0,
            device_recreations: 0,
            memory_retry_pending: false,
            disabled: false,
        }
    }

    /// renderer가 비활성화되었으면 참입니다.
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// 오류 하나에 대한 조치를 정합니다.
    pub fn on_error(&mut self, error: &BackendError) -> RecoveryAction {
        if self.disabled {
            return RecoveryAction::Disable;
        }
        let action = match error.recovery() {
            Recovery::RetryNextFrame => {
                self.timeouts = self.timeouts.saturating_add(1);
                if self.timeouts >= TIMEOUT_ESCALATION {
                    self.timeouts = 0;
                    self.surface_losses = self.surface_losses.saturating_add(1);
                    RecoveryAction::ReconfigureSurface
                } else {
                    RecoveryAction::RetryNextFrame
                }
            }
            Recovery::ReconfigureSurface => {
                self.surface_losses = self.surface_losses.saturating_add(1);
                if self.surface_losses >= SURFACE_LOST_ESCALATION {
                    self.surface_losses = 0;
                    self.recreate_device()
                } else {
                    RecoveryAction::ReconfigureSurface
                }
            }
            Recovery::PurgeCachesAndRetryOnce => {
                if self.memory_retry_pending {
                    // purge 후 재시도도 실패: 반복하지 않고 이 frame을 버립니다(XVI.5.6).
                    self.memory_retry_pending = false;
                    RecoveryAction::SkipFrame
                } else {
                    self.memory_retry_pending = true;
                    RecoveryAction::PurgeCachesAndRetry
                }
            }
            Recovery::RecreateDevice => self.recreate_device(),
            Recovery::SkipFrameAndReport => RecoveryAction::SkipFrame,
            Recovery::Disable => RecoveryAction::Disable,
        };
        if action == RecoveryAction::Disable {
            self.disabled = true;
        }
        action
    }

    fn recreate_device(&mut self) -> RecoveryAction {
        self.device_recreations = self.device_recreations.saturating_add(1);
        self.memory_retry_pending = false;
        if self.device_recreations > MAX_DEVICE_RECREATIONS {
            RecoveryAction::Disable
        } else {
            RecoveryAction::RecreateDevice
        }
    }

    /// 실패했던 작업(메모리 부족 재시도 포함)이 성공했습니다.
    pub fn operation_succeeded(&mut self) {
        self.memory_retry_pending = false;
    }

    /// frame 하나를 끝까지 제출했습니다. 연속 오류 계수를 초기화합니다.
    pub fn frame_succeeded(&mut self) {
        if !self.disabled {
            *self = RecoveryTracker::new();
        }
    }
}
