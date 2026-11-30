//! 컴포넌트별 Free Frame 트리 생성·조회·편집 (ADR-0059).
use crate::exit::ExitStatus;
use crate::json::JsonValue as J;
use crate::output::{CliError, Success};
use crate::{text_source::operation_error, views};
use std::path::Path;
use stellar_ops::component_source::{self, ComponentInfo};
use stellar_ops::core_types::{
    color::{Color, ColorSpace},
    ids::StableId,
    value::Size2,
};

fn argument(message: &str) -> CliError {
    CliError::new(ExitStatus::DataErr, "component-source-argument", message)
}
fn id(value: &str) -> Result<StableId, CliError> {
    value
        .parse()
        .map_err(|_| argument("StableId 형식이 잘못되었습니다"))
}
fn dimension(value: &str) -> Result<f32, CliError> {
    value
        .parse()
        .map_err(|_| argument("크기는 유한한 비음수여야 합니다"))
}
fn size(width: &str, height: &str) -> Result<Size2, CliError> {
    Size2::new(dimension(width)?, dimension(height)?)
        .map_err(|_| argument("크기는 유한한 비음수여야 합니다"))
}
fn fill(args: &[String]) -> Result<Option<Color>, CliError> {
    match args {
        [none] if none == "none" => Ok(None),
        [space, r, g, b, a] => {
            let space = match space.as_str() {
                "srgb" => ColorSpace::Srgb,
                "display-p3" => ColorSpace::DisplayP3,
                _ => return Err(argument("색 공간은 srgb 또는 display-p3여야 합니다")),
            };
            let channel = |s: &str| {
                s.parse::<f32>()
                    .map_err(|_| argument("유한한 RGBA 값이 필요합니다"))
            };
            Color::new(space, channel(r)?, channel(g)?, channel(b)?, channel(a)?)
                .map(Some)
                .map_err(|e| argument(&e.to_string()))
        }
        _ => Err(CliError::usage(
            "set-fill <파일> <원본 hash> none | <srgb|display-p3> <r> <g> <b> <a>",
        )),
    }
}

pub(crate) fn component_json(info: ComponentInfo, include_file: bool) -> J {
    // 원본 YAML과 같은 한 줄 색 표현입니다. 채우기가 없으면 null입니다.
    let background = info.background.map_or(J::Null, |color| {
        J::string(component_source::color_source_value(color))
    });
    let mut fields = vec![
        ("id", views::id(info.id)),
        ("root", views::id(info.root)),
        ("node_count", views::count(info.node_count)),
        ("name", J::string(info.name)),
    ];
    if include_file {
        fields.push(("file", J::string(info.file.to_string_lossy())));
    }
    fields.extend([
        ("width", J::string(info.size.width().to_string())),
        ("height", J::string(info.size.height().to_string())),
        ("background", background),
        ("source_hash", J::string(info.hash.to_string())),
    ]);
    J::object(fields)
}

/// 파일명의 이름 부분이 정의 이름과 다른 원본의 경고. 정의는 ID로 조립했습니다.
pub(crate) fn rename_diagnostics(entries: &[ComponentInfo]) -> Vec<crate::output::Diagnostic> {
    entries
        .iter()
        .filter_map(|entry| {
            let expected = entry.renamed_file()?;
            Some(crate::output::Diagnostic {
                severity: crate::output::Severity::Warning,
                code: "component-file-name-mismatch",
                message: format!(
                    "컴포넌트 {}의 파일명이 이름과 다릅니다. 정의는 ID로 읽었습니다. 파일명을 {expected}로 바꾸세요",
                    entry.id
                ),
            })
        })
        .collect()
}

pub(crate) fn run(args: &[String]) -> Result<Success, CliError> {
    const USAGE: &str = "component-source create <폴더> <이름> <id> <root-id> | check <폴더> | resize <파일> <원본 hash> <너비> <높이> | set-fill <파일> <원본 hash> <none 또는 색 공간과 RGBA> | add-frame <파일> <원본 hash> <parent-id> <새-id> <이름> <너비> <높이> | delete <파일> <원본 hash>";
    let mut diagnostics = Vec::new();
    let result = match args {
        [op, dir, name, component, root] if op == "create" => {
            let source =
                component_source::create(Path::new(dir), name.clone(), id(component)?, id(root)?)
                    .map_err(|error| operation_error(&error).with_context(dir))?;
            component_json(source, true)
        }
        [op, dir] if op == "check" => {
            let components = component_source::check(Path::new(dir))
                .map_err(|error| operation_error(&error).with_context(dir))?;
            diagnostics = rename_diagnostics(&components);
            J::object(vec![(
                "components",
                J::Array(
                    components
                        .into_iter()
                        .map(|entry| component_json(entry, true))
                        .collect(),
                ),
            )])
        }
        [op, file, hash, width, height] if op == "resize" => {
            let size = size(width, height)?;
            component_json(
                component_source::resize(Path::new(file), hash, size)
                    .map_err(|error| operation_error(&error).with_context(file))?,
                true,
            )
        }
        [op, file, hash, value @ ..] if op == "set-fill" => component_json(
            component_source::edit_root(
                Path::new(file),
                hash,
                component_source::ComponentRootEdit::Background(fill(value)?),
            )
            .map_err(|error| operation_error(&error).with_context(file))?,
            true,
        ),
        [op, file, hash, parent, child, name, width, height] if op == "add-frame" => {
            component_json(
                component_source::add_frame(
                    Path::new(file),
                    hash,
                    id(parent)?,
                    id(child)?,
                    name.clone(),
                    size(width, height)?,
                )
                .map_err(|error| operation_error(&error).with_context(file))?,
                true,
            )
        }
        // 정의 파일과 같은 이름의 interface 파일을 함께 지웁니다(ADR-0145 결정 9).
        [op, file, hash] if op == "delete" => {
            let deleted = component_source::delete(Path::new(file), hash)
                .map_err(|error| operation_error(&error).with_context(file))?;
            J::object(vec![
                ("id", views::id(deleted.id)),
                (
                    "deleted",
                    J::Array(
                        deleted
                            .files
                            .iter()
                            .map(|path| J::string(path.to_string_lossy()))
                            .collect(),
                    ),
                ),
            ])
        }
        _ => return Err(CliError::usage(USAGE)),
    };
    Ok(Success {
        result,
        diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::run;
    use stellar_ops::component_source;
    use stellar_ops::library_fixture::{component_with_property, document, sid, write_design};
    use stellar_ops::test_support::{scaffold_project, TempDir};

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    /// `component-source delete`는 프로젝트 컴포넌트 정의를 지울 때 같은 이름의 interface 파일도 함께 지웁니다. 그래서
    /// 텍스트 원본이 짝 없는 interface 때문에 읽히지 않는 상태가 되지 않습니다. 관측한 hash가 다르면 아무것도 지우지
    /// 않습니다(ADR-0145 결정 9).
    #[test]
    fn delete_removes_the_definition_with_its_interface() {
        let dir = TempDir::new("cli-component-delete");
        let root = dir.path.join("project");
        scaffold_project(&root);
        write_design(
            &root,
            document(7, &[]),
            component_with_property(sid(7, 1), sid(7, 2), "Toggle", sid(7, 3)),
        );
        let folder = root.join("design/components");
        let info = component_source::check(&folder).unwrap().remove(0);
        let name = info.file.file_name().unwrap().to_owned();
        let interface = root.join("design/interfaces").join(&name);
        assert!(interface.is_file(), "interface 원본이 있어야 함");
        let file = info.file.to_string_lossy().into_owned();

        // 관측한 hash가 다르면(다른 writer가 바꿈) 지우지 않습니다.
        let stale = "0".repeat(64);
        assert!(run(&args(&["delete", &file, &stale])).is_err());
        assert!(info.file.is_file() && interface.is_file());

        let done = run(&args(&["delete", &file, &info.hash.to_string()])).unwrap();
        let text = crate::json::write(&done.result);
        assert!(text.contains("\"deleted\":["), "{text}");
        assert!(!info.file.exists(), "정의 파일을 지움");
        assert!(!interface.exists(), "interface 파일도 함께 지움");
        // 남은 원본은 그대로 읽힙니다(짝 없는 interface 없음).
        let semantic = stellar_ops::snapshot::source_semantic(&root);
        assert!(matches!(semantic, Ok(Some(_))), "{semantic:?}");
    }
}
