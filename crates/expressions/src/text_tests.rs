//! 식 문장 시험: 무작위 AST 왕복(format → parse = 같은 AST, 같은 AST = 같은 문장)과 문법 경계.

use super::*;
use crate::ast::Literal;
use crate::ops::BinaryOp;
use std::collections::HashSet;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::gradient::{Gradient, GradientStop};
use stellar_core_types::shadow::{BlurRadius, Shadow};
use stellar_core_types::typed_value::{ResourceRef, TypographyValue};
use stellar_core_types::value::{Angle, Duration, FiniteF32, Length, Percentage, Vec2};

/// 시험용 리터럴 표기(제품 표기는 project crate가 문서 CSS 값 formatter로 정함).
struct TestSyntax;

fn num(text: &str) -> Result<f32, String> {
    let value: f32 = text.parse().map_err(|_| format!("수가 아닙니다: {text}"))?;
    if value.to_string() != text {
        return Err(format!("정규 수가 아닙니다: {text}"));
    }
    Ok(value)
}

fn color_parts(color: &Color) -> String {
    format!(
        "{} {} {} {} {}",
        color.space().tag(),
        color.r(),
        color.g(),
        color.b(),
        color.alpha()
    )
}

fn parse_color(parts: &[&str]) -> Result<Color, String> {
    let [space, r, g, b, a] = parts else {
        return Err("색은 다섯 값".into());
    };
    let space = ColorSpace::from_tag(
        space
            .parse::<u8>()
            .map_err(|_| "색 공간 번호".to_string())?,
    )
    .ok_or("색 공간")?;
    Color::new(space, num(r)?, num(g)?, num(b)?, num(a)?).map_err(|e| e.to_string())
}

impl LiteralSyntax for TestSyntax {
    fn format_value(&self, value: &TypedValue) -> Result<String, String> {
        Ok(match value {
            TypedValue::Number(v) => v.get().to_string(),
            TypedValue::Length(v) => format!("{}px", v.get()),
            TypedValue::Percentage(v) => format!("{}%", v.get()),
            TypedValue::Angle(v) => format!("{}deg", v.get()),
            TypedValue::Duration(v) => format!("{}ms", v.get()),
            TypedValue::Color(c) => format!("color({})", color_parts(c)),
            TypedValue::Gradient(g) => format!(
                "gradient({})",
                g.stops()
                    .iter()
                    .map(|s| format!("{} {} {}", color_parts(&s.color()), s.position(), s.id()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            TypedValue::Shadow(s) => format!(
                "shadow({} {} {} {})",
                s.offset().x(),
                s.offset().y(),
                s.blur().get(),
                color_parts(&s.color())
            ),
            TypedValue::Typography(t) => format!(
                "typography({})",
                t.as_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            ),
            TypedValue::ResourceRef(r) => format!("resource({})", r.id()),
            other => return Err(format!("문법 리터럴입니다: {other:?}")),
        })
    }

    fn parse_value(&self, token: &str) -> Result<TypedValue, String> {
        let finite = |v: f32| FiniteF32::new(v).map_err(|e| e.to_string());
        if let Some((name, rest)) = token.split_once('(') {
            let inner = rest.strip_suffix(')').ok_or("닫는 괄호")?;
            let parts: Vec<&str> = inner.split(' ').filter(|p| !p.is_empty()).collect();
            return match name {
                "color" => Ok(TypedValue::Color(parse_color(&parts)?)),
                "shadow" => {
                    let [x, y, blur, rest @ ..] = parts.as_slice() else {
                        return Err("shadow".into());
                    };
                    Ok(TypedValue::Shadow(Shadow::new(
                        Vec2::new(num(x)?, num(y)?).map_err(|e| e.to_string())?,
                        BlurRadius::new(num(blur)?).map_err(|e| e.to_string())?,
                        parse_color(rest)?,
                    )))
                }
                "gradient" => {
                    let mut stops = Vec::new();
                    if !inner.is_empty() {
                        for stop in inner.split(", ") {
                            let parts: Vec<&str> = stop.split(' ').collect();
                            let [color @ .., position, id] = parts.as_slice() else {
                                return Err("stop".into());
                            };
                            stops.push(
                                GradientStop::new(
                                    id.parse().map_err(|_| "stop id".to_string())?,
                                    num(position)?,
                                    parse_color(color)?,
                                )
                                .map_err(|e| e.to_string())?,
                            );
                        }
                    }
                    Ok(TypedValue::Gradient(Gradient::new(stops)))
                }
                "typography" => {
                    // 잘못된 입력 시험(`malformed_text_returns_errors_without_panicking`)이 이 표기도 지나가므로 범위를
                    // 확인해 자릅니다.
                    let bytes = (0..inner.len())
                        .step_by(2)
                        .map(|i| {
                            inner
                                .get(i..i + 2)
                                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                        })
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| "hex".to_string())?;
                    Ok(TypedValue::Typography(TypographyValue::new(bytes)))
                }
                "resource" => Ok(TypedValue::ResourceRef(ResourceRef::new(
                    inner.parse().map_err(|_| "uuid".to_string())?,
                ))),
                other => Err(format!("모르는 생성자 {other}")),
            };
        }
        for (unit, make) in [
            (
                "px",
                (|v| Length::new(v).map(TypedValue::Length)) as fn(f32) -> _,
            ),
            ("%", |v| Percentage::new(v).map(TypedValue::Percentage)),
            ("deg", |v| Angle::new(v).map(TypedValue::Angle)),
            ("ms", |v| Duration::new(v).map(TypedValue::Duration)),
        ] {
            if let Some(number) = token.strip_suffix(unit) {
                return make(num(number)?).map_err(|e| e.to_string());
            }
        }
        Ok(TypedValue::Number(finite(num(token)?)?))
    }
}

fn sid(n: u64) -> StableId {
    StableId::new_v7(1_700_000_000_000 + n, 0x0e1, n)
}

fn node_id(n: u64) -> ExprNodeId {
    ExprNodeId::new(sid(n))
}

/// 결정적 xorshift.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn float(&mut self) -> f32 {
        const VALUES: [f32; 9] = [0.0, 1.0, -2.5, 0.125, 1440.0, -0.75, 3.3, 1e-3, 65536.0];
        VALUES[self.below(VALUES.len() as u64) as usize]
    }

    fn color(&mut self) -> Color {
        let space = if self.below(2) == 0 {
            ColorSpace::Srgb
        } else {
            ColorSpace::DisplayP3
        };
        let channel = |rng: &mut Rng| [0.0, 0.25, 0.5, 1.0][rng.below(4) as usize];
        Color::new(
            space,
            channel(self),
            channel(self),
            channel(self),
            channel(self),
        )
        .unwrap()
    }

    fn value(&mut self) -> TypedValue {
        match self.below(13) {
            0 => TypedValue::Boolean(self.below(2) == 0),
            1 => TypedValue::Number(FiniteF32::new(self.float()).unwrap()),
            2 => TypedValue::String(
                [
                    "",
                    "a b",
                    "따옴표\"",
                    "역\\슬래시",
                    "줄\n바꿈",
                    "탭\t제어\u{1}",
                    "{token}",
                ][self.below(7) as usize]
                    .to_owned(),
            ),
            3 => TypedValue::Enum(EnumValue::new(self.below(4) as u32, self.below(3) as u32)),
            4 => TypedValue::Length(Length::new(self.float()).unwrap()),
            5 => TypedValue::Percentage(Percentage::new(self.float()).unwrap()),
            6 => TypedValue::Angle(Angle::new(self.float()).unwrap()),
            7 => TypedValue::Duration(Duration::new(self.float()).unwrap()),
            8 => TypedValue::Color(self.color()),
            9 => TypedValue::Gradient(Gradient::new(
                (0..self.below(3))
                    .map(|n| GradientStop::new(sid(900 + n), self.float(), self.color()).unwrap())
                    .collect(),
            )),
            10 => TypedValue::Shadow(Shadow::new(
                Vec2::new(self.float(), self.float()).unwrap(),
                BlurRadius::new(self.float().abs()).unwrap(),
                self.color(),
            )),
            11 => TypedValue::Typography(TypographyValue::new(vec![1, 2, self.below(255) as u8])),
            _ => TypedValue::ResourceRef(ResourceRef::new(sid(800 + self.below(3)))),
        }
    }

    fn value_type(&mut self) -> ExpressionType {
        let value = self.value();
        ExpressionType::of(&value)
    }

    fn reference(&mut self) -> ReferenceTarget {
        match self.below(6) {
            0 => ReferenceTarget::Token(TokenRef::new(sid(700 + self.below(5)))),
            1 => {
                let mut path = PropertyPath::new(sid(600 + self.below(3)));
                for _ in 0..self.below(3) {
                    path = path.push(PropertyKey(
                        [0x0108, 0x0002, 0x1_0000, 0xE001][self.below(4) as usize],
                    ));
                }
                match self.below(3) {
                    0 => path,
                    1 => path.with_index(self.below(9) as u32),
                    _ => path.with_key_segment(["k", "a \"b\" ]", ""][self.below(3) as usize]),
                }
            }
            .pipe(ReferenceTarget::Property),
            2 => ReferenceTarget::ComponentProperty(sid(500 + self.below(3))),
            3 => ReferenceTarget::Environment(EnvironmentKey::new(1 + self.below(11) as u32)),
            4 => ReferenceTarget::Environment(EnvironmentKey::new(40 + self.below(3) as u32)),
            _ => ReferenceTarget::Context(sid(400 + self.below(3))),
        }
    }
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}

impl<T> Pipe for T {}

struct Generator {
    rng: Rng,
    nodes: Vec<ExprNode>,
    finished: Vec<ExprNodeId>,
    next_id: u64,
}

impl Generator {
    fn child_id(&mut self, parent: ExprNodeId, slot: ChildSlot) -> ExprNodeId {
        if self.rng.below(2) == 0 {
            derived_child_id(parent, slot)
        } else {
            self.next_id += 1;
            ExprNodeId::new(StableId::new_v7(1_800_000_000_000, 0x0e2, self.next_id))
        }
    }

    /// 전위 순서로 `id` node와 subtree를 만듭니다. 이미 끝난 subtree를 공유하기도 합니다.
    fn build(&mut self, id: ExprNodeId, depth: u32) -> ExprNodeId {
        let at = self.nodes.len();
        self.nodes
            .push(ExprNode::literal(id, TypedValue::Boolean(true)));
        let kind = if depth == 0 {
            self.rng.below(2)
        } else {
            self.rng.below(7)
        };
        let child = |generator: &mut Generator, slot: ChildSlot| {
            if !generator.finished.is_empty() && generator.rng.below(6) == 0 {
                let pick = generator.rng.below(generator.finished.len() as u64) as usize;
                return ChildRef::new(slot, generator.finished[pick]);
            }
            let child_id = generator.child_id(id, slot);
            ChildRef::new(slot, generator.build(child_id, depth.saturating_sub(1)))
        };
        let node = match kind {
            0 => match self.rng.below(5) {
                0 => ExprNode::null(id, self.rng.value_type()),
                _ => ExprNode::literal(id, self.rng.value()),
            },
            1 => ExprNode::reference(id, self.rng.reference()),
            2 => {
                let op = [UnaryOp::Negate, UnaryOp::Not][self.rng.below(2) as usize];
                let operand = child(self, ChildSlot::Operand);
                ExprNode::new(id, NodePayload::Unary(op), vec![operand])
            }
            3 => {
                let op = BinaryOp::ALL[self.rng.below(BinaryOp::ALL.len() as u64) as usize];
                let lhs = child(self, ChildSlot::Lhs);
                let rhs = child(self, ChildSlot::Rhs);
                ExprNode::new(id, NodePayload::Binary(op), vec![lhs, rhs])
            }
            4 => {
                let function =
                    FunctionId::ALL[self.rng.below(FunctionId::ALL.len() as u64) as usize];
                let args = (0..function.signature().arity())
                    .map(|index| child(self, ChildSlot::Argument(index as u16)))
                    .collect();
                ExprNode::new(id, NodePayload::Call(function), args)
            }
            5 => {
                let children = [ChildSlot::Condition, ChildSlot::Then, ChildSlot::Else]
                    .into_iter()
                    .map(|slot| child(self, slot))
                    .collect();
                ExprNode::new(id, NodePayload::If, children)
            }
            _ => {
                let arms = 1 + self.rng.below(3) as usize;
                let mut children = vec![child(self, ChildSlot::Scrutinee)];
                let patterns = (0..arms).map(|_| self.rng.value()).collect();
                for index in 0..arms {
                    children.push(child(self, ChildSlot::Arm(index as u16)));
                }
                children.push(child(self, ChildSlot::Default));
                ExprNode::new(id, NodePayload::Match(patterns), children)
            }
        };
        self.nodes[at] = node;
        self.finished.push(id);
        id
    }
}

fn random_ast(seed: u64) -> ExpressionAst {
    let mut generator = Generator {
        rng: Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
        nodes: Vec::new(),
        finished: Vec::new(),
        next_id: 1_000,
    };
    let root = node_id(seed);
    let depth = 1 + (seed % 5) as u32;
    generator.build(root, depth);
    ExpressionAst::new(root, generator.nodes).expect("생성한 AST는 유효합니다")
}

/// 검증 기준(ADR-0161 결정 5): 무작위 AST 100개가 format → parse로 같은 AST가 되고, 같은 AST는 같은 문장이며, 정규형
/// 읽기를 통과합니다. 공유 node·유도 id·임의 id·모든 node 종류·모든 값 타입을 섞습니다.
#[test]
fn random_asts_round_trip_through_formula_text() {
    let mut shared = 0;
    let mut annotated = 0;
    let mut kinds = HashSet::new();
    let mut value_types = HashSet::new();
    for seed in 1..=100u64 {
        let ast = random_ast(seed);
        for node in ast.nodes() {
            kinds.insert(std::mem::discriminant(node.payload()));
            if let NodePayload::Literal(Literal::Value(value)) = node.payload() {
                value_types.insert(value.type_tag());
            }
        }
        let text = format(&ast, &TestSyntax).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        let read = parse(&text, ast.root(), &TestSyntax)
            .unwrap_or_else(|e| panic!("seed {seed}: {e}\n{text}"));
        assert_eq!(read, ast, "seed {seed}: {text}");
        assert_eq!(
            read.to_canonical_bytes().unwrap(),
            ast.to_canonical_bytes().unwrap(),
            "seed {seed}"
        );
        assert_eq!(format(&read, &TestSyntax).unwrap(), text, "seed {seed}");
        assert_eq!(
            parse_canonical(&text, ast.root(), &TestSyntax).unwrap(),
            ast
        );
        shared += usize::from(text.contains('^'));
        annotated += usize::from(text.contains('@'));
    }
    assert!(shared > 20, "공유 node 사례가 충분해야 합니다: {shared}");
    assert!(
        annotated > 30,
        "id 표기 사례가 충분해야 합니다: {annotated}"
    );
    assert_eq!(kinds.len(), 7, "모든 node 종류");
    assert_eq!(value_types.len(), 13, "모든 값 타입");
}

/// 깊이가 정확히 `depth`인 부호 반전 사슬(Negate `depth - 1`개 + 수 리터럴 잎). `fresh`면 child id가 유도 id와 달라 모든
/// child에 id 표기가 붙습니다(정규 문장의 문법 중첩이 가장 깊은 모양: `(-(…))@<id>`).
fn negate_chain(depth: usize, fresh: bool) -> ExpressionAst {
    let mut ids = vec![node_id(1)];
    for k in 1..depth {
        ids.push(if fresh {
            node_id(1_000 + k as u64)
        } else {
            derived_child_id(ids[k - 1], ChildSlot::Operand)
        });
    }
    let mut nodes: Vec<ExprNode> = ids
        .windows(2)
        .map(|pair| ExprNode::unary(pair[0], UnaryOp::Negate, pair[1]))
        .collect();
    nodes.push(ExprNode::literal(
        ids[depth - 1],
        TypedValue::Number(FiniteF32::new(1.0).unwrap()),
    ));
    ExpressionAst::new(ids[0], nodes).unwrap()
}

/// 같은 연산자로 이은 왼쪽 결합 줄(`terms`항).
fn chain(op: &str, terms: usize) -> String {
    let leaf = if matches!(op, "and" | "or") {
        "true"
    } else {
        "1"
    };
    let mut text = leaf.to_owned();
    for _ in 1..terms {
        text.push_str(&format!(" {op} {leaf}"));
    }
    text
}

/// 문장 하나를 `stack` bytes stack의 thread에서 읽고(읽히면 다시 씁니다) 읽혔는지 돌려줍니다. stack이 넘치면 process가
/// 멈추므로 이 함수가 돌아온 것 자체가 stack 안에서 끝났다는 확인입니다.
fn parse_on_stack(stack: usize, text: String) -> bool {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || match parse(&text, node_id(1), &TestSyntax) {
            Ok(ast) => {
                format(&ast, &TestSyntax).unwrap();
                true
            }
            Err(_) => false,
        })
        .unwrap()
        .join()
        .unwrap()
}

/// 검증 기준(ADR-0161 Security): 깊은 문장은 stack이 넘치기 전에 오류입니다. 왼쪽 결합 연산 1만 항 줄은 반복으로 읽고
/// 항마다 깊이를 확인하므로 512 KiB stack에서 오류로 끝납니다. 괄호·단항 중첩은 `MAX_NESTING`에서 멈추고, 상한 안의
/// 가장 깊은 문장들도 작은 stack에서 읽고 씁니다. 잰 문장 가운데 가장 많은 stack을 쓴 것은 두 상한을 함께 채운 문장입니다:
/// `match`·`if`·호출·연산 자리 63겹(AST 깊이 64) 안에 괄호 64겹(문법 중첩 128). 괄호를 한 겹 더 두면 거부되지만 거부되기
/// 전까지 거의 같은 stack을 씁니다. 측정한 최대 필요량은 release 224 KiB, debug 1,056 KiB이고 아래 크기는 그 약 1.3배입니다.
#[test]
fn deep_formulas_are_bounded_on_small_stacks() {
    const KIB: usize = 1024;
    for op in ["+", "-", "*", "and", "or"] {
        assert!(!parse_on_stack(512 * KIB, chain(op, 10_000)), "{op}");
    }
    let nesting_stack = if cfg!(debug_assertions) {
        1344 * KIB
    } else {
        288 * KIB
    };
    let around = |n: usize, open: &str, close: &str, inner: &str| {
        format!("{}{inner}{}", open.repeat(n), close.repeat(n))
    };
    let wrap = |n: usize, open: &str, close: &str| around(n, open, close, "1");
    // AST 깊이 63단계를 만드는 머리(바깥 `(` 하나에 문법 중첩 한 단계)와 그 안에 둘 괄호 수.
    let heads = [
        ("match(1, 1 => ", ", else => 1)"),
        ("match(", ", 1 => 1, else => 1)"),
        ("match(1, 1 => 1, else => ", ")"),
        ("if(", ", 1, 1)"),
        ("if(true, ", ", 1)"),
        ("abs(", ")"),
        ("clamp(1, 1, ", ")"),
        ("1 + (", ")"),
        ("not ", ""),
    ];
    let both_limits = |extra: usize| {
        heads.map(|(open, close)| {
            let parens = wrap(MAX_NESTING - MAX_DEPTH + extra, "(", ")");
            around(MAX_DEPTH - 1, open, close, &parens)
        })
    };
    for rejected in [
        wrap(10_000, "(", ")"),
        wrap(10_000, "-(", ")"),
        wrap(10_000, "abs(", ")"),
        format!("{}true", "not ".repeat(10_000)),
        format!("{}true", "- ".repeat(10_000)),
    ]
    .into_iter()
    .chain(both_limits(1))
    {
        assert!(
            !parse_on_stack(nesting_stack, rejected.clone()),
            "{}",
            &rejected[..rejected.len().min(40)]
        );
    }
    let fresh = format(&negate_chain(MAX_DEPTH, true), &TestSyntax).unwrap();
    for accepted in [
        wrap(MAX_NESTING - 1, "(", ")"),
        wrap(MAX_DEPTH - 1, "-(", ")"),
        wrap(MAX_DEPTH - 1, "abs(", ")"),
        wrap(MAX_DEPTH - 1, "1 + (", ")"),
        wrap(MAX_DEPTH / 2, "(-(", "))"),
        fresh,
    ]
    .into_iter()
    .chain(both_limits(0))
    {
        assert!(
            parse_on_stack(nesting_stack, accepted.clone()),
            "{}",
            &accepted[..accepted.len().min(40)]
        );
    }
}
