//! 식 문장 시험: 무작위 AST 왕복(format → parse = 같은 AST, 같은 AST = 같은 문장)과 문법 경계.

use super::*;
use crate::ops::BinaryOp;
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

/// 검증 기준(ADR-0161 결정 5): 무작위 AST 2,000개가 format → parse로 같은 AST가 되고, 같은 AST는 같은 문장이며, 정규형
/// 읽기를 통과합니다. 공유 node·유도 id·임의 id·모든 node 종류·모든 값 타입을 섞습니다.
#[test]
fn random_asts_round_trip_through_formula_text() {
    let mut shared = 0;
    let mut annotated = 0;
    for seed in 1..=2_000u64 {
        let ast = random_ast(seed);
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
    assert!(shared > 50, "공유 node 사례가 충분해야 합니다: {shared}");
    assert!(
        annotated > 500,
        "id 표기 사례가 충분해야 합니다: {annotated}"
    );
}

fn read(text: &str) -> ExpressionAst {
    parse(text, node_id(1), &TestSyntax).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// 손으로 쓴 식은 id 표기 없이 읽히고, 다시 쓰면 같은 문장입니다. 연산자 결합 수준·왼쪽 결합에 필요한 괄호만 남습니다.
#[test]
fn hand_written_formulas_need_no_ids_and_keep_minimal_parentheses() {
    let token = sid(7);
    for text in [
        format!("{{token {token}}} * 2 + 4px"),
        "(1 + 2) * 3".to_owned(),
        "1 - (2 - 3)".to_owned(),
        "1 - 2 - 3".to_owned(),
        "-{env viewport_width} / 2".to_owned(),
        "-(4px)".to_owned(),
        "-4px".to_owned(),
        "not ({env reduced_motion} or false)".to_owned(),
        "{env platform} == enum(3758096385) 2 and {env os_version} >= 17004".to_owned(),
        "(1 < 2) == true".to_owned(),
        "clamp({component-property 0195c530-3acd-7bc1-8414-c213f61cb965}, 4px, 16px)".to_owned(),
        "if({context 0195c530-3acd-7bc1-8414-c213f61cb965}, #ff0000, null(color))".to_owned(),
        "match({env color_scheme}, enum(3758096386) 0 => \"light\", enum(3758096386) 1 => \"dark\", else => \"\")"
            .to_owned(),
        "{property 0195c530-3acd-7bc1-8414-c213f61cb965 0x0108 [\"w\"]} % 3".to_owned(),
        "concat(\"a\\\"b\", format_number(1.5, 0))".to_owned(),
        "{env 99} + 1".to_owned(),
    ] {
        let text = text.replace("#ff0000", "color(1 1 0 0 1)");
        let ast = read(&text);
        assert_eq!(format(&ast, &TestSyntax).unwrap(), text);
        assert!(!format(&ast, &TestSyntax).unwrap().contains('@'));
    }
}

/// 문법 경계: 음수 리터럴과 부호 반전, 비교 이어 쓰기, 모르는 이름·인자 수, 정규형이 아닌 공백, root id 표기.
#[test]
fn formula_boundaries_are_rejected_or_kept_distinct() {
    let literal = read("-4px");
    assert!(matches!(
        literal.node(literal.root()).unwrap().payload(),
        NodePayload::Literal(_)
    ));
    let negate = read("-(4px)");
    assert!(matches!(
        negate.node(negate.root()).unwrap().payload(),
        NodePayload::Unary(UnaryOp::Negate)
    ));
    assert_ne!(literal, negate);
    assert!(parse("1 < 2 < 3", node_id(1), &TestSyntax).is_err());
    assert!(parse("unknown(1)", node_id(1), &TestSyntax).is_err());
    assert!(parse("min(1)", node_id(1), &TestSyntax).is_err());
    assert!(parse("1 +", node_id(1), &TestSyntax).is_err());
    assert!(parse("1 2", node_id(1), &TestSyntax).is_err());
    assert!(parse("{planet x}", node_id(1), &TestSyntax).is_err());
    assert!(
        parse("{env 1}", node_id(1), &TestSyntax).is_err(),
        "등록 key는 이름"
    );
    assert!(parse("match(1, else => 2)", node_id(1), &TestSyntax).is_err());
    assert!(parse("\"끝없는", node_id(1), &TestSyntax).is_err());
    // 공백이 다른 문장은 읽지만 정규형은 아닙니다.
    assert_eq!(read("1+2"), read("1 + 2"));
    assert!(parse_canonical("1+2", node_id(1), &TestSyntax).is_err());
    assert!(parse_canonical("(1 + 2)", node_id(1), &TestSyntax).is_err());
    // root id는 문장 밖에서 정합니다.
    let other = sid(55);
    assert!(parse(&format!("(1 + 2)@{other}"), node_id(1), &TestSyntax).is_err());
    // 공유 node 참조가 없는 node를 가리키면 거부합니다.
    assert!(parse(&format!("1 + ^{other}"), node_id(1), &TestSyntax).is_err());
}

/// 유도 id는 결정적이고 부모·slot마다 다르며 UUIDv8입니다(형식 계약 golden).
#[test]
fn derived_child_ids_are_stable_v8_and_distinct() {
    let parent = ExprNodeId::new(
        "0195c530-3acd-7bc1-8414-c213f61cb965"
            .parse::<StableId>()
            .unwrap(),
    );
    let lhs = derived_child_id(parent, ChildSlot::Lhs);
    assert_eq!(lhs.stable_id().version(), 8);
    assert_eq!(lhs.stable_id().variant(), 0b10);
    assert_eq!(lhs.to_string(), "41c4aaf3-7142-8eb9-b5f0-07f2c8b0459e");
    let mut seen = BTreeSet::new();
    for slot in [
        ChildSlot::Operand,
        ChildSlot::Lhs,
        ChildSlot::Rhs,
        ChildSlot::Argument(0),
        ChildSlot::Argument(1),
        ChildSlot::Condition,
        ChildSlot::Then,
        ChildSlot::Else,
        ChildSlot::Scrutinee,
        ChildSlot::Arm(0),
        ChildSlot::Arm(1),
        ChildSlot::Default,
    ] {
        assert!(seen.insert(derived_child_id(parent, slot)));
    }
    assert_ne!(
        derived_child_id(node_id(2), ChildSlot::Lhs),
        derived_child_id(node_id(3), ChildSlot::Lhs)
    );
}

/// 타입 이름은 텍스트 원본 문법이고 왕복합니다.
#[test]
fn type_source_names_round_trip() {
    use crate::types::TypeSpec;
    for value_type in [
        ExpressionType::Boolean,
        ExpressionType::Enum(crate::types::EnumTypeId::new(3329)),
        ExpressionType::ResourceRef,
    ] {
        for spec in [
            TypeSpec::required(value_type),
            TypeSpec::optional(value_type),
        ] {
            assert_eq!(TypeSpec::from_source_name(&spec.source_name()), Some(spec));
        }
    }
    assert_eq!(ExpressionType::from_source_name("enum(07)"), None);
    assert_eq!(ExpressionType::from_source_name("Length"), None);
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

/// 검증 기준(ADR-0161 결정 1): writer와 parser는 같은 AST 깊이(`MAX_DEPTH`)를 셉니다. 상한 안의 AST는 모양(부호 반전
/// 괄호, id 표기, 왼쪽 결합 줄)과 관계없이 쓰고 다시 읽으며, 상한을 넘으면 쓰기와 읽기가 모두 오류입니다.
#[test]
fn writer_and_parser_count_the_same_depth() {
    for fresh in [false, true] {
        let ast = negate_chain(MAX_DEPTH, fresh);
        let text = format(&ast, &TestSyntax).unwrap();
        assert_eq!(parse(&text, ast.root(), &TestSyntax).unwrap(), ast);
        assert!(format(&negate_chain(MAX_DEPTH + 1, fresh), &TestSyntax).is_err());
    }
    let negations = |n: usize| format!("{}1{}", "-(".repeat(n), ")".repeat(n));
    let inside = negations(MAX_DEPTH - 1);
    let ast = parse(&inside, node_id(1), &TestSyntax).unwrap();
    assert_eq!(format(&ast, &TestSyntax).unwrap(), inside);
    assert!(parse(&negations(MAX_DEPTH), node_id(1), &TestSyntax).is_err());
    // 왼쪽 결합 줄의 AST 깊이는 항 수입니다.
    for op in ["+", "-", "*", "/", "%", "and", "or"] {
        let inside = chain(op, MAX_DEPTH);
        let ast = parse(&inside, node_id(1), &TestSyntax).unwrap();
        assert_eq!(format(&ast, &TestSyntax).unwrap(), inside, "{op}");
        let error = parse(&chain(op, MAX_DEPTH + 1), node_id(1), &TestSyntax).unwrap_err();
        assert!(error.message.contains("단계보다 깊습니다"), "{op}: {error}");
    }
    // 괄호는 AST node가 아니므로 정규형은 `1`이고 문법 중첩만 셉니다.
    let parens = |n: usize| format!("{}1{}", "(".repeat(n), ")".repeat(n));
    assert!(parse(&parens(MAX_NESTING - 1), node_id(1), &TestSyntax).is_ok());
    assert!(parse(&parens(MAX_NESTING), node_id(1), &TestSyntax).is_err());
    let nots = format!("{}true", "not ".repeat(MAX_DEPTH - 1));
    let ast = parse(&nots, node_id(1), &TestSyntax).unwrap();
    assert_eq!(format(&ast, &TestSyntax).unwrap(), nots);
    // 깊이를 세지 않는 공유 node 참조(`^`)는 깊이 `MAX_DEPTH`의 node 아래에도 옵니다: `1 + -(-(…(-^<lhs>)…))`.
    for chain in [MAX_DEPTH - 1, MAX_DEPTH] {
        let root = node_id(1);
        let lhs = derived_child_id(root, ChildSlot::Lhs);
        let mut ids = vec![derived_child_id(root, ChildSlot::Rhs)];
        for k in 1..chain {
            ids.push(derived_child_id(ids[k - 1], ChildSlot::Operand));
        }
        let mut nodes = vec![
            ExprNode::binary(root, BinaryOp::Add, lhs, ids[0]),
            ExprNode::literal(lhs, TypedValue::Number(FiniteF32::new(1.0).unwrap())),
        ];
        for (k, id) in ids.iter().enumerate() {
            let operand = ids.get(k + 1).copied().unwrap_or(lhs);
            nodes.push(ExprNode::unary(*id, UnaryOp::Negate, operand));
        }
        let ast = ExpressionAst::new(root, nodes).unwrap();
        if chain < MAX_DEPTH {
            let text = format(&ast, &TestSyntax).unwrap();
            assert!(text.contains(&format!("(-^{lhs})")), "{text}");
            assert_eq!(parse(&text, root, &TestSyntax).unwrap(), ast);
        } else {
            assert!(format(&ast, &TestSyntax).is_err());
        }
    }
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

/// 검증 기준(ADR-0161 Security): 깊은 문장은 stack이 넘치기 전에 오류입니다. 왼쪽 결합 연산 10만 항 줄은 반복으로 읽고
/// 항마다 깊이를 확인하므로 512 KiB·2 MiB stack에서 오류로 끝납니다. 괄호·단항 중첩은 `MAX_NESTING`에서 멈추고, 상한 안의
/// 가장 깊은 문장들도 작은 stack에서 읽고 씁니다. 잰 문장 가운데 가장 많은 stack을 쓴 것은 두 상한을 함께 채운 문장입니다:
/// `match`·`if`·호출·연산 자리 63겹(AST 깊이 64) 안에 괄호 64겹(문법 중첩 128). 괄호를 한 겹 더 두면 거부되지만 거부되기
/// 전까지 거의 같은 stack을 씁니다. 측정한 최대 필요량은 release 224 KiB, debug 1,056 KiB이고 아래 크기는 그 약 1.3배입니다.
#[test]
fn deep_formulas_are_bounded_on_small_stacks() {
    const KIB: usize = 1024;
    for stack in [512 * KIB, 2048 * KIB] {
        for op in ["+", "-", "*", "and", "or"] {
            assert!(!parse_on_stack(stack, chain(op, 100_000)), "{op}");
        }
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
        wrap(100_000, "(", ")"),
        wrap(100_000, "-(", ")"),
        wrap(100_000, "abs(", ")"),
        format!("{}true", "not ".repeat(100_000)),
        format!("{}true", "- ".repeat(100_000)),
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

/// 검증 기준(ADR-0161 Security): 닫히지 않은 `null(` 타입 이름은 panic하지 않고 위치와 함께 오류입니다. 예전에는
/// `null(enum(`처럼 `enum(` 뒤에 `)`가 없으면 범위 밖을 잘라 process가 멈췄습니다.
#[test]
fn unclosed_null_type_is_an_error_not_a_panic() {
    for text in [
        "null(",
        "null(color",
        "null(enum(",
        "null(enum(3",
        "null(enum(3)",
        "1 + null(enum(",
        "if(true, null(enum(, 1)",
    ] {
        let error = parse(text, node_id(1), &TestSyntax).unwrap_err();
        assert!(
            error.message.contains("괄호가 닫히지 않았습니다"),
            "{text}: {error}"
        );
        assert_eq!(
            error.at,
            text.find("null(").unwrap() + "null(".len(),
            "{text}"
        );
        assert!(
            parse_canonical(text, node_id(1), &TestSyntax).is_err(),
            "{text}"
        );
        assert!(parse_value_literal(text, &TestSyntax).is_err(), "{text}");
    }
    // 닫힌 타입 이름은 그대로 읽습니다.
    for text in ["null(color)", "null(enum(3329))", "1 + null(enum(3))"] {
        let ast = read(text);
        assert_eq!(format(&ast, &TestSyntax).unwrap(), text);
    }
    assert!(parse("null(enum(3)))", node_id(1), &TestSyntax).is_err());
    assert!(parse("null(planet)", node_id(1), &TestSyntax).is_err());
}

/// 검증 기준(ADR-0161 Security): 문법 조각을 무작위로 이어 붙인 문장 20만 개를 읽기 함수 다섯 개(`parse`,
/// `parse_canonical`, `parse_value_literal`, `parse_path_text`, `parse_path_prefix`)에 넣어도 panic하지 않습니다. 조각에는
/// 닫히지 않은 괄호·문자열·escape, 여러 byte 글자, 깊은 식 머리가 섞여 있습니다.
#[test]
fn malformed_text_returns_errors_without_panicking() {
    let id = sid(9);
    let uuid = id.to_string();
    let fragments: Vec<String> = [
        "(",
        ")",
        "((",
        "))",
        "null(",
        "null",
        "enum(",
        "enum(3329)",
        "enum(3329) 1",
        "color",
        "length?",
        "1",
        "-",
        "-1",
        ".5",
        "16px",
        "50%",
        "#",
        "\"",
        "\"a\"",
        "\\",
        "\\u{",
        "\\u{41}",
        "}",
        "{",
        "{token ",
        "{property ",
        "{env ",
        "{env viewport_width}",
        "{context ",
        "{component-property ",
        " 0x",
        " 0x0108",
        " [",
        " [3]",
        " [\"",
        "]",
        "^",
        "@",
        ",",
        ", ",
        " => ",
        "else",
        "if(",
        "match(",
        "abs(",
        "clamp(",
        "not ",
        "and",
        " or ",
        " + ",
        " * ",
        " == ",
        "<",
        "true",
        "false",
        " ",
        "color(",
        "gradient(",
        "shadow(",
        "typography(",
        "resource(",
        "한",
        "é",
        "\u{0}",
        "\n",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain([uuid.clone(), format!("^{uuid}"), format!("@{uuid}")])
    .collect();
    let mut rng = Rng(0x5eed_1234_abcd_ef01);
    let mut panicked = Vec::new();
    let mut read_some = 0usize;
    for _ in 0..200_000 {
        let mut text = String::new();
        for _ in 0..1 + rng.below(12) {
            text.push_str(&fragments[rng.below(fragments.len() as u64) as usize]);
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut read = 0;
            read += usize::from(parse(&text, node_id(1), &TestSyntax).is_ok());
            read += usize::from(parse_canonical(&text, node_id(1), &TestSyntax).is_ok());
            read += usize::from(parse_value_literal(&text, &TestSyntax).is_ok());
            read += usize::from(parse_path_text(&text).is_ok());
            read += usize::from(parse_path_prefix(&text).is_ok());
            read
        }));
        match outcome {
            Ok(read) => read_some += usize::from(read > 0),
            Err(_) => panicked.push(text),
        }
    }
    assert!(
        panicked.is_empty(),
        "panic {}건, 처음 다섯: {:?}",
        panicked.len(),
        &panicked[..panicked.len().min(5)]
    );
    assert!(
        read_some > 1_000,
        "읽히는 문장도 섞여야 합니다: {read_some}"
    );
}

/// 문장 앞의 속성 경로는 경로 문법으로 끝을 찾습니다(문자열 key 안의 ` = `에서 나누지 않음).
#[test]
fn path_prefix_ends_by_grammar() {
    let path = PropertyPath::new(sid(1))
        .push(PropertyKey(0x0104))
        .with_key_segment("a = b");
    let line = format!("{} = true", path_text(&path));
    let (read, rest) = parse_path_prefix(&line).unwrap();
    assert_eq!(read, path);
    assert_eq!(rest, " = true");
    assert_eq!(parse_path_text(&path_text(&path)).unwrap(), path);
    assert!(parse_path_text(&line).is_err());
    assert!(
        parse_path_prefix(&format!("{} 0x104 = 1", sid(1))).is_err(),
        "정규형만"
    );
}
