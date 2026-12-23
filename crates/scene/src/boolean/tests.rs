use super::*;

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y).unwrap()
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> PathGeometry {
    PathGeometry::new(vec![
        PathCommand::MoveTo(v(x, y)),
        PathCommand::LineTo(v(x + w, y)),
        PathCommand::LineTo(v(x + w, y + h)),
        PathCommand::LineTo(v(x, y + h)),
        PathCommand::Close,
    ])
    .unwrap()
}

fn operand(geometry: PathGeometry) -> BooleanOperand {
    BooleanOperand {
        geometry,
        fill_rule: FillRule::NonZero,
        transform: Transform2D::identity(),
    }
}

fn area(op: BooleanOp, operands: &[BooleanOperand]) -> f64 {
    signed_area(&evaluate_boolean(op, operands).unwrap()).abs()
}

fn squares() -> [BooleanOperand; 2] {
    // A = [0,10]², B = [5,15]²: 겹침 25.
    [
        operand(rect(0.0, 0.0, 10.0, 10.0)),
        operand(rect(5.0, 5.0, 10.0, 10.0)),
    ]
}

#[test]
fn four_operations_on_overlapping_squares_match_analytic_area() {
    // 검증 기준(XII.10.30): 4개 연산 analytic fixture 허용 오차.
    let ops = squares();
    assert_eq!(area(BooleanOp::Union, &ops), 175.0);
    assert_eq!(area(BooleanOp::Intersect, &ops), 25.0);
    assert_eq!(area(BooleanOp::Subtract, &ops), 75.0);
    assert_eq!(area(BooleanOp::Exclude, &ops), 150.0);
}
