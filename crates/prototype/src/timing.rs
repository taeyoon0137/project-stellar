//! timing function evaluator와 값 보간 (XXX.3.2, ADR-0025 결정 1.2·2.7, ADR-0094 결정 6).
//!
//! 결과는 (MotionSpec, 경과 논리 시간)의 순수 함수입니다. 계산은 IEEE-754 기본 연산(사칙연산·비교)만 쓰며, libm
//! 초월함수(지수·삼각·거듭제곱·로그)는 플랫폼마다 결과가 다를 수 있어 쓰지 않습니다(ADR-0006). 모든 중간 계산은 `f64`이고
//! 결과 값을 저장 타입(`f32`)으로 한 번 반올림합니다.
//!
//! - `linear`: 진행률 그대로.
//! - `cubic-bezier`: x(t) = p를 [`BEZIER_ITERATIONS`]번 고정 이분법으로 풀고 y(t)를 씁니다.
//! - `steps`: CSS Easing 1의 step 공식(before flag 없음).
//! - `spring`: 끝값까지 거리 1을 0→1로 놓고 [`SPRING_STEP_MS`] 고정 step의 semi-implicit Euler로 적분합니다. step 사이는
//!   선형 보간하고, 지속 시간이 끝나면 정확히 1입니다.
//!
//! 보간([`interpolate`])은 같은 타입 끝값 사이에서만 합니다. Color는 저장 색공간의 encoded 채널을 alpha로 곱한
//! (premultiplied) 값을 선형 보간하고 결과 alpha로 나눕니다(결과 alpha가 0이면 채널 0). 진행률이 [0, 1]을 벗어나면
//! (overshoot) alpha는 [0, 1]로 자릅니다.

use stellar_core_types::color::Color;
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::{Angle, Duration, FiniteF32, Length, Percentage};
use stellar_document::motion::{
    check_endpoints, EndpointError, MotionSpec, StepPosition, TimingFunction,
};

/// cubic-bezier 이분법 반복 횟수(고정).
pub const BEZIER_ITERATIONS: u32 = 64;
/// spring 적분 step(ms).
pub const SPRING_STEP_MS: f64 = 1.0;

fn bezier(a: f64, b: f64, t: f64) -> f64 {
    // B(t) = 3(1-t)^2 t a + 3(1-t) t^2 b + t^3
    let u = 1.0 - t;
    3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
}

fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, p: f64) -> f64 {
    if p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    // x1·x2 ∈ [0, 1]이므로 x(t)는 [0, 1]에서 단조 증가합니다.
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..BEZIER_ITERATIONS {
        let mid = (lo + hi) * 0.5;
        if bezier(x1, x2, mid) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier(y1, y2, (lo + hi) * 0.5)
}

fn steps(count: u32, position: StepPosition, p: f64) -> f64 {
    let n = count as f64;
    let mut step = (p * n).floor();
    if matches!(position, StepPosition::JumpStart | StepPosition::JumpBoth) {
        step += 1.0;
    }
    let jumps = match position {
        StepPosition::JumpStart | StepPosition::JumpEnd => n,
        StepPosition::JumpNone => n - 1.0,
        StepPosition::JumpBoth => n + 1.0,
    };
    if p >= 0.0 && step < 0.0 {
        step = 0.0;
    }
    if p <= 1.0 && step > jumps {
        step = jumps;
    }
    step / jumps
}

fn spring(mass: f64, stiffness: f64, damping: f64, velocity: f64, elapsed_ms: f64) -> f64 {
    let h = SPRING_STEP_MS / 1000.0;
    let mut x = 0.0f64;
    let mut v = velocity;
    let whole = elapsed_ms.floor();
    let steps = whole as u64;
    let step = |x: &mut f64, v: &mut f64| {
        let a = (-stiffness * (*x - 1.0) - damping * *v) / mass;
        *v += a * h;
        *x += *v * h;
    };
    for _ in 0..steps {
        step(&mut x, &mut v);
    }
    let frac = elapsed_ms - whole;
    if frac > 0.0 {
        let (mut nx, mut nv) = (x, v);
        step(&mut nx, &mut nv);
        x + (nx - x) * frac
    } else {
        x
    }
}

/// `timing`으로 진행률을 계산합니다. `elapsed_ms`는 지연을 뺀 경과 시간입니다. 결과는 overshoot 때 [0, 1]을 벗어날 수
/// 있습니다.
pub fn eased_progress(timing: TimingFunction, duration_ms: f64, elapsed_ms: f64) -> f64 {
    if elapsed_ms <= 0.0 {
        return match timing {
            TimingFunction::Steps { count, position } => steps(count, position, 0.0),
            _ => 0.0,
        };
    }
    if duration_ms <= 0.0 || elapsed_ms >= duration_ms {
        return 1.0;
    }
    let p = elapsed_ms / duration_ms;
    match timing {
        TimingFunction::Linear => p,
        TimingFunction::CubicBezier { x1, y1, x2, y2 } => {
            cubic_bezier(x1 as f64, y1 as f64, x2 as f64, y2 as f64, p)
        }
        TimingFunction::Steps { count, position } => steps(count, position, p),
        TimingFunction::Spring {
            mass,
            stiffness,
            damping,
            initial_velocity,
        } => spring(
            mass as f64,
            stiffness as f64,
            damping as f64,
            initial_velocity as f64,
            elapsed_ms,
        ),
    }
}

fn lerp(a: f32, b: f32, q: f64) -> f64 {
    a as f64 + (b as f64 - a as f64) * q
}

fn finite(v: f64) -> Result<FiniteF32, EndpointError> {
    FiniteF32::new(v as f32).map_err(|_| EndpointError::Missing)
}

/// 같은 타입 끝값 `start`·`end`를 진행률 `q`로 보간합니다.
pub fn interpolate(
    start: &TypedValue,
    end: &TypedValue,
    q: f64,
) -> Result<TypedValue, EndpointError> {
    check_endpoints(Some(start), Some(end))?;
    Ok(match (start, end) {
        (TypedValue::Number(a), TypedValue::Number(b)) => {
            TypedValue::Number(finite(lerp(a.get(), b.get(), q))?)
        }
        (TypedValue::Length(a), TypedValue::Length(b)) => {
            TypedValue::Length(Length::from_raw(finite(lerp(a.get(), b.get(), q))?))
        }
        (TypedValue::Percentage(a), TypedValue::Percentage(b)) => {
            TypedValue::Percentage(Percentage::from_raw(finite(lerp(a.get(), b.get(), q))?))
        }
        (TypedValue::Angle(a), TypedValue::Angle(b)) => {
            TypedValue::Angle(Angle::from_raw(finite(lerp(a.get(), b.get(), q))?))
        }
        (TypedValue::Duration(a), TypedValue::Duration(b)) => {
            TypedValue::Duration(Duration::from_raw(finite(lerp(a.get(), b.get(), q))?))
        }
        (TypedValue::Color(a), TypedValue::Color(b)) => {
            TypedValue::Color(interpolate_color(*a, *b, q)?)
        }
        _ => {
            return Err(EndpointError::NotInterpolable(
                stellar_expressions::types::ExpressionType::of(start),
            ))
        }
    })
}

/// premultiplied encoded 채널 선형 보간(같은 색공간).
pub fn interpolate_color(a: Color, b: Color, q: f64) -> Result<Color, EndpointError> {
    if a.space() != b.space() {
        return Err(EndpointError::ColorSpaceMismatch);
    }
    let (aa, ba) = (a.alpha() as f64, b.alpha() as f64);
    let alpha = (aa + (ba - aa) * q).clamp(0.0, 1.0);
    let channel = |ca: f32, cb: f32| -> f32 {
        let pa = ca as f64 * aa;
        let pb = cb as f64 * ba;
        let p = pa + (pb - pa) * q;
        if alpha > 0.0 {
            (p / alpha) as f32
        } else {
            0.0
        }
    };
    Color::new(
        a.space(),
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
        alpha as f32,
    )
    .map_err(|_| EndpointError::Missing)
}

/// MotionSpec 한 대상의 표본: 시작 뒤 `elapsed_ms`(지연 포함)에서의 값과 끝났는지.
pub fn sample(
    spec: &MotionSpec,
    start: &TypedValue,
    end: &TypedValue,
    elapsed_ms: f64,
) -> Result<(TypedValue, bool), EndpointError> {
    let active = elapsed_ms - spec.delay_ms() as f64;
    let duration = spec.duration_ms() as f64;
    if active >= duration {
        check_endpoints(Some(start), Some(end))?;
        return Ok((end.clone(), true));
    }
    if active < 0.0 {
        // 지연 동안은 시작값을 유지합니다(CSS transition before phase).
        check_endpoints(Some(start), Some(end))?;
        return Ok((start.clone(), false));
    }
    let q = eased_progress(spec.timing(), duration, active);
    Ok((interpolate(start, end, q)?, false))
}
