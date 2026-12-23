//! 테스트 전용 레이아웃 fixture 생성기 (X.11.1, ADR-0076).
//!
//! [`generate_corpus`]는 고정 seed의 SplitMix64로 입력을 만듭니다. 생성기는 엔진 입력을 CSS 값으로 바꾸기 전
//! corpus(X.11.1)와 같은 seed·같은 난수 호출 순서를 그대로 쓰고, 각 선택을 속성 모델 4.3절 변환 표의 CSS
//! longhand로 냅니다. 그래서 node id·tree 모양·길이 값이 이전 corpus와 같고, 결과 차이는 CSS 의미 차이에서만
//! 옵니다(보고서 IX.11.4·IX.11.5의 변경 목록). 형제·baseline 기준 배치처럼 CSS 값이 없는 선택은 `auto` inset으로
//! 냅니다. 길이는 1/4 px 배수(정확한 f32)이고, 자식 삽입 순서와 node 목록 순서를 섞어 visual order 규칙을 함께
//! 검사합니다.

use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::value::{FiniteF32, Insets, Length, Percentage, Transform2D};

use crate::geometry::Axis;
use crate::input::{IntrinsicContent, LayoutContent, LayoutInput, LayoutNode};
use crate::style::{
    AspectRatio, ContentAlignment, Display, FlexBasis, FlexDirection, FlexWrap, GridLine,
    ItemAlignment, LayoutStyle, LengthPercentageAuto, MaxSize, MaxTrackSize, MinTrackSize,
    Position, SelfAlignment, Size, TrackSize,
};

/// corpus 배치 방식 (X.11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CorpusMode {
    /// block root 안 `position: absolute` 자식(inset·백분율 위치).
    Absolute,
    /// `display: flex` root.
    Flex,
    /// `display: grid` root(track 목록과 line 배치).
    Grid,
    /// 한 칸 `display: grid` root(모든 자식 `grid-area: 1 / 1`, 이전 Overlay).
    GridArea,
    /// block root 안 부모 변 기준 inset만 가진 absolute 자식.
    Inset,
}

impl CorpusMode {
    /// 모든 배치 방식(golden 순서).
    pub const ALL: [CorpusMode; 5] = [
        CorpusMode::Absolute,
        CorpusMode::Flex,
        CorpusMode::Grid,
        CorpusMode::GridArea,
        CorpusMode::Inset,
    ];

    /// 이름(fixture name 접두사).
    pub const fn name(self) -> &'static str {
        match self {
            CorpusMode::Absolute => "absolute",
            CorpusMode::Flex => "flex",
            CorpusMode::Grid => "grid",
            CorpusMode::GridArea => "grid-area",
            CorpusMode::Inset => "inset",
        }
    }
}

impl fmt::Display for CorpusMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// fixture 하나 (X.11.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutFixture {
    /// `"<mode>-<순번>"`.
    pub name: String,
    /// 배치 방식.
    pub mode: CorpusMode,
    /// 생성 seed.
    pub seed: u64,
    /// 레이아웃 입력.
    pub input: LayoutInput,
}

// --- 결정적 생성기 ---

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// `lo..=hi` 정수.
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        let span = u64::try_from(i64::from(hi) - i64::from(lo) + 1).unwrap_or(1);
        lo + i32::try_from(self.next() % span).unwrap_or(0)
    }

    /// `percent`% 확률.
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    /// `lo..=hi` px의 1/4 px 배수 길이.
    fn length(&mut self, lo: i32, hi: i32) -> Length {
        quarter(self.range(lo * 4, hi * 4))
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        let index = usize::try_from(self.next() % items.len() as u64).unwrap_or(0);
        items[index]
    }
}

/// `quarters / 4` px(정확한 f32).
fn quarter(quarters: i32) -> Length {
    Length::new(quarters as f32 / 4.0).unwrap_or(Length::from_raw(FiniteF32::ZERO))
}

fn factor(quarters: i32) -> FiniteF32 {
    FiniteF32::new(quarters as f32 / 4.0).unwrap_or(FiniteF32::ZERO)
}

fn percent(value: i32) -> Percentage {
    Percentage::new(value as f32).unwrap_or(Percentage::from_raw(FiniteF32::ZERO))
}

fn px(length: Length) -> LengthPercentageAuto {
    LengthPercentageAuto::Length(length)
}

/// 이전 corpus 생성기의 축 크기 선택(속성 모델 4.3절 변환 표의 왼쪽 열).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    /// `<length>`.
    Px(Length),
    /// 콘텐츠 크기(`fit-content`).
    Content,
    /// `<percentage>`.
    Percent(Percentage),
    /// 부모 영역 채움(문맥별 longhand 조합).
    Stretch,
}

/// 축 크기 선택을 쓰는 부모 문맥.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    /// block root 안 absolute 자식.
    Absolute,
    /// flex item main 축.
    FlexMain,
    /// flex item cross 축.
    FlexCross,
    /// grid item(영역 안 정렬).
    GridItem,
}

/// 축 크기 선택을 style에 씁니다(4.3절).
fn apply_choice(style: &mut LayoutStyle, axis: Axis, choice: Choice, context: Context) {
    let size = match choice {
        Choice::Px(length) => Size::Length(length),
        Choice::Content => Size::FitContent,
        Choice::Percent(p) => Size::Percentage(p),
        Choice::Stretch => Size::Auto,
    };
    match axis {
        Axis::Horizontal => style.width = size,
        Axis::Vertical => style.height = size,
    }
    match (choice, context) {
        (Choice::Stretch, Context::FlexMain) => {
            style.flex_grow = factor(4);
            style.flex_shrink = factor(4);
            style.flex_basis = FlexBasis::Length(quarter(0));
            match axis {
                Axis::Horizontal => style.min_width = Size::Length(quarter(0)),
                Axis::Vertical => style.min_height = Size::Length(quarter(0)),
            }
        }
        (_, Context::FlexMain) => {
            style.flex_grow = FiniteF32::ZERO;
            style.flex_shrink = FiniteF32::ZERO;
            style.flex_basis = FlexBasis::Auto;
        }
        (Choice::Stretch, Context::FlexCross) => {
            style.align_self = SelfAlignment::Item(ItemAlignment::Stretch);
        }
        (Choice::Stretch, Context::GridItem) => match axis {
            Axis::Horizontal => style.justify_self = SelfAlignment::Item(ItemAlignment::Stretch),
            Axis::Vertical => style.align_self = SelfAlignment::Item(ItemAlignment::Stretch),
        },
        (Choice::Stretch, Context::Absolute) => {
            let (start, end) = style.insets(axis);
            let fill = |inset: LengthPercentageAuto| match inset {
                LengthPercentageAuto::Auto => px(quarter(0)),
                other => other,
            };
            match axis {
                Axis::Horizontal => {
                    style.left = fill(start);
                    style.right = fill(end);
                }
                Axis::Vertical => {
                    style.top = fill(start);
                    style.bottom = fill(end);
                }
            }
        }
        _ => {}
    }
}

/// fixture 안 node 생성 상태.
struct Builder {
    rng: Rng,
    seed: u64,
    nodes: Vec<LayoutNode>,
}

/// leaf 하나와 그 축 크기 선택.
struct Leaf {
    node: LayoutNode,
    width: Choice,
    height: Choice,
}

impl Builder {
    fn new(seed: u64) -> Builder {
        Builder {
            rng: Rng(seed),
            seed,
            nodes: Vec::new(),
        }
    }

    fn id(&self, n: usize) -> StableId {
        let n = n as u64;
        StableId::new_v7(
            1_700_000_000_000 + n,
            (self.seed & 0x0fff) as u16,
            self.seed ^ (n << 32),
        )
    }

    fn key(n: usize) -> OrderKey {
        let [_, hi, mid, lo] = (n as u32 + 1).to_be_bytes();
        OrderKey::from_bytes(vec![hi, mid, lo, 1]).unwrap_or_else(|_| OrderKey::between(None, None))
    }

    fn push(&mut self, node: LayoutNode) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    fn attach(&mut self, parent: usize, children: &[usize]) {
        let mut order: Vec<usize> = (0..children.len()).collect();
        for i in (1..order.len()).rev() {
            let j = usize::try_from(self.rng.next() % (i as u64 + 1)).unwrap_or(0);
            order.swap(i, j);
        }
        for position in order {
            let child_id = self.nodes[children[position]].id;
            self.nodes[parent].children.push(crate::input::LayoutChild {
                id: child_id,
                order_key: Builder::key(position),
            });
        }
    }

    fn intrinsic(&mut self) -> LayoutContent {
        let width = self.rng.length(2, 80);
        let height = self.rng.length(2, 40);
        let baseline = if self.rng.chance(50) {
            Some(self.rng.length(1, 30))
        } else {
            None
        };
        LayoutContent::Intrinsic(IntrinsicContent {
            width,
            height,
            baseline,
        })
    }

    fn choice(&mut self, allow_stretch: bool) -> Choice {
        match self.rng.range(0, if allow_stretch { 3 } else { 2 }) {
            0 => Choice::Px(self.rng.length(0, 120)),
            1 => Choice::Content,
            2 => Choice::Percent(percent(self.rng.range(5, 100))),
            _ => Choice::Stretch,
        }
    }

    fn padding(&mut self) -> Insets {
        let mut v = [0.0f32; 4];
        for value in &mut v {
            *value = self.rng.range(0, 48) as f32 / 4.0;
        }
        Insets::new(v[0], v[1], v[2], v[3])
            .unwrap_or_else(|_| Insets::new(0.0, 0.0, 0.0, 0.0).expect("0은 유한"))
    }

    fn limits(&mut self, style: &mut LayoutStyle) {
        if self.rng.chance(25) {
            let min = self.rng.range(0, 40);
            let max = min + self.rng.range(0, 80);
            style.min_width = Size::Length(quarter(min * 4));
            style.max_width = MaxSize::Length(quarter(max * 4));
        }
        if self.rng.chance(25) {
            let min = self.rng.range(0, 30);
            style.min_height = Size::Length(quarter(min * 4));
        }
    }

    /// leaf 자식 하나(콘텐츠 크기 축이 있으면 intrinsic 콘텐츠).
    fn leaf(&mut self, n: usize, allow_stretch: bool) -> Leaf {
        let width = self.choice(allow_stretch);
        let height = self.choice(allow_stretch);
        let mut style = LayoutStyle::default();
        self.limits(&mut style);
        let mut node = LayoutNode::new(self.id(n));
        if (width == Choice::Content || height == Choice::Content) && self.rng.chance(80) {
            node = node.with_content(self.intrinsic());
        }
        if self.rng.chance(10) {
            style.display = Display::None;
        }
        if self.rng.chance(15) {
            let a = self.rng.range(-2, 2) as f32;
            node = node.with_transform(
                Transform2D::new(a, 1.0, -1.0, a, 3.0, -2.0)
                    .unwrap_or_else(|_| Transform2D::identity()),
            );
        }
        if self.rng.chance(10) && (width != Choice::Content || height != Choice::Content) {
            let w = self.rng.range(4, 16) as f32 / 4.0;
            let h = self.rng.range(4, 16) as f32 / 4.0;
            style.aspect_ratio = AspectRatio::new(w, h);
        }
        node.style = style;
        Leaf {
            node,
            width,
            height,
        }
    }

    fn root(&mut self, display: Display) -> (usize, LayoutStyle) {
        let width = if self.rng.chance(80) {
            Size::Length(self.rng.length(80, 400))
        } else {
            Size::FitContent
        };
        let height = if self.rng.chance(80) {
            Size::Length(self.rng.length(60, 300))
        } else {
            Size::FitContent
        };
        let style = LayoutStyle {
            display,
            width,
            height,
            padding: self.padding(),
            ..LayoutStyle::default()
        };
        let node = LayoutNode::new(self.id(0)).with_style(style.clone());
        (self.push(node), style)
    }

    fn finish(self, mode: CorpusMode, index: usize) -> LayoutFixture {
        let root = self.nodes[0].id;
        let mut nodes = self.nodes;
        if self.seed % 2 == 1 {
            nodes.reverse();
        }
        LayoutFixture {
            name: format!("{}-{index:03}", mode.name()),
            mode,
            seed: self.seed,
            input: LayoutInput::new(root, nodes),
        }
    }
}

fn inset_offset(rng: &mut Rng) -> LengthPercentageAuto {
    if rng.chance(25) {
        LengthPercentageAuto::Percentage(percent(rng.range(-10, 50)))
    } else {
        px(rng.length(-20, 100))
    }
}

fn absolute_fixture(seed: u64, index: usize) -> LayoutFixture {
    let mut b = Builder::new(seed);
    let (root, _) = b.root(Display::Block);
    let count = b.rng.range(1, 6) as usize;
    let mut children = Vec::new();
    for n in 0..count {
        let leaf = b.leaf(1 + n, true);
        let mut node = leaf.node;
        node.style.position = Position::Absolute;
        for (axis, choice) in [
            (Axis::Horizontal, leaf.width),
            (Axis::Vertical, leaf.height),
        ] {
            let pick = b
                .rng
                .range(0, if choice == Choice::Stretch { 3 } else { 2 });
            let (start, end) = match pick {
                0 => (LengthPercentageAuto::Auto, LengthPercentageAuto::Auto),
                1 => (inset_offset(&mut b.rng), LengthPercentageAuto::Auto),
                2 => (LengthPercentageAuto::Auto, inset_offset(&mut b.rng)),
                _ => (inset_offset(&mut b.rng), inset_offset(&mut b.rng)),
            };
            match axis {
                Axis::Horizontal => {
                    node.style.left = start;
                    node.style.right = end;
                }
                Axis::Vertical => {
                    node.style.top = start;
                    node.style.bottom = end;
                }
            }
            apply_choice(&mut node.style, axis, choice, Context::Absolute);
        }
        children.push(b.push(node));
    }
    if b.rng.chance(40) {
        let parent = children[0];
        if matches!(b.nodes[parent].content, LayoutContent::None) {
            let mut grandchildren = Vec::new();
            for g in 0..b.rng.range(1, 3) as usize {
                let id = b.id(20 + g);
                let w = b.rng.length(1, 40);
                let h = b.rng.length(1, 40);
                let x = b.rng.length(0, 30);
                let y = b.rng.length(0, 30);
                grandchildren.push(b.push(LayoutNode::new(id).with_style(LayoutStyle {
                    position: Position::Absolute,
                    left: px(x),
                    top: px(y),
                    width: Size::Length(w),
                    height: Size::Length(h),
                    ..LayoutStyle::default()
                })));
            }
            b.attach(parent, &grandchildren);
        }
    }
    b.attach(root, &children);
    b.finish(CorpusMode::Absolute, index)
}

fn flex_fixture(seed: u64, index: usize) -> LayoutFixture {
    let mut b = Builder::new(seed);
    let horizontal = b.rng.chance(50);
    let reverse = b.rng.pick(&[false, true]);
    let gap = b.rng.length(0, 16);
    let justify = b.rng.pick(&[
        ContentAlignment::FlexStart,
        ContentAlignment::Center,
        ContentAlignment::FlexEnd,
        ContentAlignment::SpaceBetween,
        ContentAlignment::SpaceAround,
        ContentAlignment::SpaceEvenly,
    ]);
    let align = b.rng.pick(&[
        ItemAlignment::FlexStart,
        ItemAlignment::Center,
        ItemAlignment::FlexEnd,
        ItemAlignment::Stretch,
    ]);
    let wrap = b.rng.pick(&[FlexWrap::NoWrap, FlexWrap::Wrap]);
    let cross_gap = b.rng.length(0, 12);
    let lines = b.rng.pick(&[
        ContentAlignment::FlexStart,
        ContentAlignment::Center,
        ContentAlignment::FlexEnd,
        ContentAlignment::SpaceBetween,
        ContentAlignment::SpaceAround,
        ContentAlignment::SpaceEvenly,
        ContentAlignment::Stretch,
    ]);
    let (root, _) = b.root(Display::Flex);
    {
        let style = &mut b.nodes[root].style;
        style.flex_direction = match (horizontal, reverse) {
            (true, false) => FlexDirection::Row,
            (true, true) => FlexDirection::RowReverse,
            (false, false) => FlexDirection::Column,
            (false, true) => FlexDirection::ColumnReverse,
        };
        let (main_gap, other_gap) = (gap, cross_gap);
        if horizontal {
            style.column_gap = main_gap;
            style.row_gap = other_gap;
        } else {
            style.row_gap = main_gap;
            style.column_gap = other_gap;
        }
        style.justify_content = justify;
        style.align_items = align;
        style.flex_wrap = wrap;
        style.align_content = lines;
    }
    let (main, cross) = if horizontal {
        (Axis::Horizontal, Axis::Vertical)
    } else {
        (Axis::Vertical, Axis::Horizontal)
    };
    let count = b.rng.range(1, 8) as usize;
    let mut children = Vec::new();
    for n in 0..count {
        let leaf = b.leaf(1 + n, true);
        let mut node = leaf.node;
        let (main_choice, cross_choice) = if horizontal {
            (leaf.width, leaf.height)
        } else {
            (leaf.height, leaf.width)
        };
        apply_choice(&mut node.style, main, main_choice, Context::FlexMain);
        apply_choice(&mut node.style, cross, cross_choice, Context::FlexCross);
        if main_choice != Choice::Stretch && b.rng.chance(60) {
            let basis = match b.rng.range(0, 2) {
                0 => FlexBasis::Auto,
                1 => FlexBasis::Length(b.rng.length(0, 80)),
                _ => FlexBasis::Percentage(percent(b.rng.range(0, 60))),
            };
            node.style.flex_grow = factor(b.rng.range(0, 12));
            node.style.flex_shrink = factor(b.rng.range(0, 8));
            node.style.flex_basis = basis;
        }
        children.push(b.push(node));
    }
    b.attach(root, &children);
    b.finish(CorpusMode::Flex, index)
}

/// 이전 track 선택(`Fraction`은 export와 같은 `minmax(0px, <n>fr)`, 속성 모델 4.4절).
fn track(rng: &mut Rng) -> TrackSize {
    match rng.range(0, 5) {
        0 => TrackSize::length(rng.length(0, 80)),
        1 => TrackSize::fr_from_zero(factor(rng.range(1, 12))),
        2 => TrackSize::MIN_CONTENT,
        3 => TrackSize::MAX_CONTENT,
        4 => TrackSize::minmax(
            MinTrackSize::Length(rng.length(0, 30)),
            MaxTrackSize::Fraction(factor(rng.range(1, 8))),
        ),
        _ => TrackSize::minmax(
            MinTrackSize::MinContent,
            MaxTrackSize::Length(rng.length(30, 90)),
        ),
    }
}

fn line(n: i32) -> GridLine {
    GridLine::Line(i16::try_from(n).unwrap_or(1))
}

fn span(n: i32) -> GridLine {
    GridLine::Span(u16::try_from(n).unwrap_or(1))
}

fn grid_fixture(seed: u64, index: usize) -> LayoutFixture {
    let mut b = Builder::new(seed);
    let columns: Vec<TrackSize> = (0..b.rng.range(1, 4)).map(|_| track(&mut b.rng)).collect();
    let rows: Vec<TrackSize> = (0..b.rng.range(0, 3)).map(|_| track(&mut b.rng)).collect();
    let column_count = columns.len() as i32;
    let column_gap = b.rng.length(0, 12);
    let row_gap = b.rng.length(0, 12);
    let implicit_row = if b.rng.chance(50) {
        TrackSize::length(b.rng.length(4, 40))
    } else {
        TrackSize::MAX_CONTENT
    };
    let (root, _) = b.root(Display::Grid);
    {
        let style = &mut b.nodes[root].style;
        style.grid_template_columns = columns;
        style.grid_template_rows = rows;
        style.column_gap = column_gap;
        style.row_gap = row_gap;
        style.grid_auto_rows = vec![implicit_row];
    }
    let count = b.rng.range(1, 8) as usize;
    let mut children = Vec::new();
    for n in 0..count {
        let leaf = b.leaf(1 + n, true);
        let mut node = leaf.node;
        apply_choice(
            &mut node.style,
            Axis::Horizontal,
            leaf.width,
            Context::GridItem,
        );
        apply_choice(
            &mut node.style,
            Axis::Vertical,
            leaf.height,
            Context::GridItem,
        );
        let column_span = b.rng.range(1, column_count);
        let style = &mut node.style;
        match b.rng.range(0, 2) {
            0 => {
                let start = b.rng.range(1, column_count - column_span + 1);
                let row = b.rng.range(1, 4);
                let row_span = b.rng.range(1, 2);
                style.grid_column_start = line(start);
                style.grid_column_end = span(column_span);
                style.grid_row_start = line(row);
                style.grid_row_end = span(row_span);
            }
            1 => {
                style.grid_column_start = span(column_span);
                style.grid_row_start = span(b.rng.range(1, 2));
            }
            _ => {
                let start = b.rng.range(1, column_count - column_span + 1);
                style.grid_column_start = line(start);
                style.grid_column_end = span(column_span);
            }
        }
        children.push(b.push(node));
    }
    b.attach(root, &children);
    b.finish(CorpusMode::Grid, index)
}

fn grid_area_fixture(seed: u64, index: usize) -> LayoutFixture {
    let mut b = Builder::new(seed);
    let alignments = [
        ItemAlignment::Start,
        ItemAlignment::Center,
        ItemAlignment::End,
    ];
    let horizontal = b.rng.pick(&alignments);
    let vertical = b.rng.pick(&alignments);
    let (root, _) = b.root(Display::Grid);
    b.nodes[root].style.justify_items = horizontal;
    b.nodes[root].style.align_items = vertical;
    let count = b.rng.range(1, 6) as usize;
    let mut children = Vec::new();
    for n in 0..count {
        let leaf = b.leaf(1 + n, true);
        let mut node = leaf.node;
        apply_choice(
            &mut node.style,
            Axis::Horizontal,
            leaf.width,
            Context::GridItem,
        );
        apply_choice(
            &mut node.style,
            Axis::Vertical,
            leaf.height,
            Context::GridItem,
        );
        node.style.grid_column_start = line(1);
        node.style.grid_row_start = line(1);
        children.push(b.push(node));
    }
    b.attach(root, &children);
    b.finish(CorpusMode::GridArea, index)
}

fn inset_fixture(seed: u64, index: usize) -> LayoutFixture {
    let mut b = Builder::new(seed);
    let (root, _) = b.root(Display::Block);
    let count = b.rng.range(1, 6) as usize;
    let mut children = Vec::new();
    for n in 0..count {
        let stretch_width = b.rng.chance(30);
        let width = if stretch_width {
            Size::Auto
        } else {
            Size::Length(b.rng.length(4, 80))
        };
        let content_height = b.rng.chance(40);
        let height = if content_height {
            Size::FitContent
        } else {
            Size::Length(b.rng.length(4, 60))
        };
        let mut node = LayoutNode::new(b.id(1 + n)).with_style(LayoutStyle {
            position: Position::Absolute,
            width,
            height,
            ..LayoutStyle::default()
        });
        if content_height {
            node = node.with_content(b.intrinsic());
        }
        let has_previous = n > 0;
        let offset = |rng: &mut Rng| rng.length(-10, 60);
        // 가로 시작: 형제 기준(CSS 값 없음 → static position), 가운데(CSS 값 없음 → static position), 부모 왼쪽.
        match (has_previous, b.rng.range(0, 2)) {
            (true, 0) => {
                let _ = offset(&mut b.rng);
            }
            (_, 1) if !stretch_width => {
                let _ = offset(&mut b.rng);
            }
            _ => node.style.left = px(offset(&mut b.rng)),
        }
        if stretch_width {
            if node.style.left == LengthPercentageAuto::Auto {
                node.style.left = px(quarter(0));
            }
            node.style.right = px(quarter(b.rng.range(0, 40) * 4));
        }
        match (has_previous, b.rng.range(0, 5)) {
            (true, 0) | (true, 1) => {
                let _ = offset(&mut b.rng);
            }
            (_, 2) => {
                let value = offset(&mut b.rng);
                node.style.bottom = px(quarter(-(value.get() * 4.0) as i32));
            }
            (_, 3) if b.rng.chance(30) => {}
            (_, 4) if b.rng.chance(20) => {
                let _ = offset(&mut b.rng);
            }
            _ => node.style.top = px(offset(&mut b.rng)),
        }
        children.push(b.push(node));
    }
    b.attach(root, &children);
    b.finish(CorpusMode::Inset, index)
}

/// 배치 방식마다 `per_mode`개 fixture를 결정적으로 생성합니다(`CorpusMode::ALL` 순서).
///
/// seed의 배치 방식 번호는 이전 corpus와 같습니다(absolute = Free 0, flex = Stack 1, grid = Grid 2, grid-area = Overlay 3,
/// inset = Constraint 4).
pub fn generate_corpus(per_mode: usize) -> Vec<LayoutFixture> {
    let mut fixtures = Vec::with_capacity(per_mode * CorpusMode::ALL.len());
    for mode in CorpusMode::ALL {
        let m: u64 = match mode {
            CorpusMode::Absolute => 0,
            CorpusMode::Flex => 1,
            CorpusMode::Grid => 2,
            CorpusMode::GridArea => 3,
            CorpusMode::Inset => 4,
        };
        for index in 0..per_mode {
            let seed = 0x5354_4c59_0000_0000 ^ (m << 24) ^ index as u64;
            let fixture = match mode {
                CorpusMode::Absolute => absolute_fixture(seed, index),
                CorpusMode::Flex => flex_fixture(seed, index),
                CorpusMode::Grid => grid_fixture(seed, index),
                CorpusMode::GridArea => grid_area_fixture(seed, index),
                CorpusMode::Inset => inset_fixture(seed, index),
            };
            fixtures.push(fixture);
        }
    }
    fixtures
}
