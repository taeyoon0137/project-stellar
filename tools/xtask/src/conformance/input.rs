//! 항목 입력 준비 (XXVIII.2.2, ADR-0171).
//!
//! 파일 대상은 입력 bytes(binary는 `.hex`를 푼 bytes)이고, 디렉터리 대상(`text-source`)은 corpus 디렉터리의 임시
//! 사본입니다. runner는 사본에 `generate` 지시([`Generate`])로 큰 파일·symlink·`._` 이름 파일을 만든 뒤 구현에 넘기고, 판정이 끝나면
//! 지웁니다. 구현이 입력을 바꿔도 corpus는 그대로입니다.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::corpus::{decode_hex_text, Corpus, Entry, Generate};
use super::official::Input;

/// 준비한 입력. 디렉터리 사본은 drop하면 지웁니다.
#[derive(Debug)]
pub enum PreparedInput {
    /// 파일 bytes.
    Bytes(Vec<u8>),
    /// 디렉터리 임시 사본.
    Directory(TempInput),
}

impl PreparedInput {
    /// 구현에 넘길 입력.
    pub fn as_input(&self) -> Input<'_> {
        match self {
            PreparedInput::Bytes(bytes) => Input::Bytes(bytes),
            PreparedInput::Directory(temp) => Input::Directory(temp.design()),
        }
    }
}

/// 디렉터리 입력의 임시 사본(`<임시 폴더>/design`). drop하면 임시 폴더를 지웁니다.
#[derive(Debug)]
pub struct TempInput {
    root: PathBuf,
    design: PathBuf,
}

impl TempInput {
    fn new() -> io::Result<TempInput> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "stellar-conformance-dir-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let design = root.join("design");
        Ok(TempInput { root, design })
    }

    /// 구현에 넘기는 `design` 폴더.
    pub fn design(&self) -> &Path {
        &self.design
    }
}

impl Drop for TempInput {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 항목 입력을 준비합니다.
pub fn prepare(corpus: &Corpus, entry: &Entry) -> Result<PreparedInput, String> {
    let path = corpus.dir.join(&entry.file);
    if entry.target.is_directory() {
        return materialize(&path, &entry.generate)
            .map(PreparedInput::Directory)
            .map_err(|e| format!("{}: {e}", entry.file));
    }
    let raw = std::fs::read(&path).map_err(|e| format!("{}: {e}", entry.file))?;
    if entry.target.is_binary() {
        let text = String::from_utf8(raw).map_err(|_| format!("{}: UTF-8이 아님", entry.file))?;
        decode_hex_text(&text)
            .map(PreparedInput::Bytes)
            .map_err(|e| format!("{}: {e}", entry.file))
    } else {
        Ok(PreparedInput::Bytes(raw))
    }
}

/// `source` 디렉터리를 임시 `design` 폴더로 복사하고 `generate` 지시를 적용합니다.
fn materialize(source: &Path, generate: &[Generate]) -> Result<TempInput, String> {
    let temp = TempInput::new().map_err(|e| format!("임시 폴더: {e}"))?;
    copy_tree(source, temp.design())?;
    for directive in generate {
        apply(temp.design(), directive)?;
    }
    Ok(temp)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let entries = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
        let kind = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", entry.path().display()))?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
        } else {
            return Err(format!(
                "{}: 일반 파일이나 폴더가 아님",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

/// 지시 하나를 적용합니다. 지시가 만드는 경로는 아직 없어야 하고, 이미 있는 상위 구성 요소가 symlink이면 안 됩니다.
/// 앞 지시가 만든 symlink를 따라 임시 폴더 밖에 쓰거나 복사한 입력을 덮지 않게 합니다(ADR-0171 Security). 경로의
/// `..`·절대 경로는 manifest 검사([`Generate::parse`])가 이미 거부했습니다.
fn apply(design: &Path, directive: &Generate) -> Result<(), String> {
    match directive {
        Generate::Zeros { dir, count, bytes } => {
            for relative in Generate::zero_paths(dir, *count) {
                let file = new_path(design, &relative)?;
                // 0x00 bytes는 sparse 파일로 만듭니다(디스크를 거의 쓰지 않음).
                create_new(&file)
                    .and_then(|file| file.set_len(*bytes))
                    .map_err(|e| format!("{relative}: {e}"))?;
            }
            Ok(())
        }
        Generate::Symlink { path, target } => {
            let link = new_path(design, path)?;
            symlink(target, &link).map_err(|e| format!("{path}: {e}"))
        }
        Generate::Bytes { path, bytes } => {
            let file = new_path(design, path)?;
            create_new(&file)
                .and_then(|mut file| io::Write::write_all(&mut file, bytes))
                .map_err(|e| format!("{path}: {e}"))
        }
    }
}

/// `design` 아래 새 경로 `relative`(`/` 구분)를 만들 준비를 합니다: 이미 있는 상위 구성 요소는 symlink가 아닌 폴더여야
/// 하고, 없는 상위 폴더는 만들며, 경로 자체는 아직 없어야 합니다. 만들 경로를 돌려줍니다.
fn new_path(design: &Path, relative: &str) -> Result<PathBuf, String> {
    let parts: Vec<&str> = relative
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let Some((last, parents)) = parts.split_last() else {
        return Err(format!("{relative}: 빈 경로"));
    };
    let mut path = design.to_path_buf();
    for (index, part) in parents.iter().enumerate() {
        path.push(part);
        let prefix = parts[..=index].join("/");
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "{relative}: 상위 경로 {prefix}가 symlink라 그 아래에 만들지 않습니다"
                ))
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(format!("{relative}: 상위 경로 {prefix}가 폴더가 아닙니다")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                std::fs::create_dir(&path).map_err(|e| format!("{relative}: {prefix}: {e}"))?;
            }
            Err(error) => return Err(format!("{relative}: {prefix}: {error}")),
        }
    }
    path.push(last);
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(format!(
            "{relative}: 이미 있는 symlink 자리라 만들지 않습니다"
        )),
        Ok(_) => Err(format!("{relative}: 이미 있는 경로라 만들지 않습니다")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(error) => Err(format!("{relative}: {error}")),
    }
}

/// 없는 경로에만 새 파일을 만듭니다(그 사이 생긴 항목이나 symlink를 따라 쓰지 않음).
fn create_new(path: &Path) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

#[cfg(unix)]
fn symlink(target: &str, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_target: &str, _link: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "이 플랫폼에서는 symlink 지시를 만들 수 없습니다",
    ))
}
