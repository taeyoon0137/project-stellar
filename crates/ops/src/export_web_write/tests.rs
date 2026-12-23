//! XXII.5.2 검증: user file preservation fixture.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use stellar_codegen::output::GeneratedFiles;

use super::*;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "stellar-web-write-{tag}-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn files(pairs: &[(&str, &str)]) -> GeneratedFiles {
    let mut out = GeneratedFiles::new();
    for (path, content) in pairs {
        out.insert(path, content).expect("insert");
    }
    out
}

fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    list_files(dir)
        .expect("list")
        .into_iter()
        .map(|p| {
            let bytes = fs::read(dir.join(&p)).expect("read");
            (p, bytes)
        })
        .collect()
}

#[test]
fn user_files_are_never_overwritten() {
    // 검증 기준(XXII.5.2): user file preservation fixture.
    let temp = TempDir::new("user");
    let out = temp.0.join("web");
    replace_directory(&out, &files(&[("index.html", "<p>1</p>")])).expect("first");
    // 생성 디렉터리 안에 사용자가 파일을 더하면 다음 생성은 거부되고 아무것도 바뀌지 않습니다.
    fs::write(out.join("notes.md"), "사용자 메모").expect("user");
    fs::write(out.join("index.html"), "사용자가 고친 HTML").expect("edit");
    let before = snapshot(&out);
    let error = replace_directory(&out, &files(&[("index.html", "<p>2</p>")])).unwrap_err();
    assert!(matches!(&error, WriteError::UserFiles(list) if list == &["notes.md".to_string()]));
    assert_eq!(snapshot(&out), before);
    // manifest 없는 사용자 디렉터리는 비어 있지 않으면 쓰지 않습니다.
    let mine = temp.0.join("mine");
    fs::create_dir_all(mine.join("src")).unwrap();
    fs::write(mine.join("src/app.js"), "console.log(1)").unwrap();
    let before = snapshot(&mine);
    let error = replace_directory(&mine, &files(&[("index.html", "<p>x</p>")])).unwrap_err();
    assert!(matches!(&error, WriteError::UserFiles(list) if list == &["src/app.js".to_string()]));
    assert_eq!(snapshot(&mine), before);
    // 생성 디렉터리 안에 사용자가 만든 빈 디렉터리도 사용자 항목이라 지우지 않습니다.
    let web = temp.0.join("web2");
    replace_directory(&web, &files(&[("index.html", "<p>1</p>")])).expect("first");
    fs::create_dir(web.join("assets")).unwrap();
    let error = replace_directory(&web, &files(&[("index.html", "<p>2</p>")])).unwrap_err();
    assert!(matches!(&error, WriteError::UserFiles(list) if list == &["assets/".to_string()]));
    assert!(web.join("assets").is_dir());
    // Simulate a file arriving after the initial check, just before the swap.
    let late = temp.0.join("late");
    replace_directory(&late, &files(&[("a.css", "x")])).unwrap();
    let staged = temp.0.join("staged");
    fs::create_dir(&staged).unwrap();
    fs::write(late.join("notes.txt"), "keep").unwrap();
    let error = install_directory(&late, &staged, true).unwrap_err();
    assert!(matches!(error, WriteError::UserFiles(_)));
    assert_eq!(fs::read_to_string(late.join("notes.txt")).unwrap(), "keep");
    fs::remove_file(late.join("notes.txt")).unwrap();
    fs::create_dir(&staged).unwrap();
    fs::write(late.join(MANIFEST), "broken").unwrap();
    let error = install_directory(&late, &staged, true).unwrap_err();
    assert!(matches!(error, WriteError::InvalidManifest(path) if path == late.join(MANIFEST)));
    // 파일 경로는 디렉터리가 아니므로 거부합니다.
    let error = replace_directory(&mine.join("src/app.js"), &files(&[("a.css", "x")])).unwrap_err();
    assert!(matches!(error, WriteError::NotADirectory(_)));
}
