//! QA 샘플 생성 example(`examples/qa_sample_project.rs`)이 텍스트 원본을 쓰고 commit까지 끝내는지 확인합니다.
//!
//! example의 생성 함수를 그대로 부릅니다. 고치기 전 example은 chunk cache에만 써서 `git commit`이 "nothing to commit"으로
//! 실패하고 만든 폴더를 지웠습니다.

#[path = "../examples/qa_sample_project.rs"]
#[allow(dead_code)]
mod qa_sample;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use stellar_git_porcelain::discovery::{discover_git, GitDiscoveryConfig};
use stellar_git_porcelain::runner::GitRunner;
use stellar_git_porcelain::version::probe_git_version;
use stellar_project::document_io::session::{decode_source, read_source};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let path =
            std::env::temp_dir().join(format!("stellar-qa-sample-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 4×4 빨간 PNG.
fn png() -> Vec<u8> {
    fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc = 0xffff_ffffu32;
        for byte in kind.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        out.extend_from_slice(&(!crc).to_be_bytes());
        out
    }
    // 줄마다 filter byte 0과 빨간 픽셀 4개.
    let row = [0u8, 0xff, 0, 0, 0xff, 0, 0, 0xff, 0, 0, 0xff, 0, 0];
    let raw: Vec<u8> = row.repeat(4);
    // 압축하지 않은 deflate block 하나(zlib 머리·Adler-32 포함).
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend_from_slice(&(raw.len() as u16).to_le_bytes());
    zlib.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
    zlib.extend_from_slice(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut header = Vec::new();
    header.extend_from_slice(&4u32.to_be_bytes());
    header.extend_from_slice(&4u32.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(chunk(b"IHDR", &header));
    out.extend(chunk(b"IDAT", &zlib));
    out.extend(chunk(b"IEND", &[]));
    out
}

fn git_output(dir: &Path, config: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", config)
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[cfg(unix)]
#[test]
fn sample_is_committed_as_text_source_and_leaves_a_clean_tree() {
    let Some(git) = discover_git(&GitDiscoveryConfig::default()) else {
        return; // 시스템 Git 없음.
    };
    let version = probe_git_version(&git).unwrap();
    let dir = TempDir::new();
    let config = dir.0.join("gitconfig");
    std::fs::write(
        &config,
        "[user]\n name = QA Fixture\n email = qa@stellar.invalid\n",
    )
    .unwrap();
    let runner = GitRunner::new(git, vec![], Duration::from_secs(30)).with_env_overrides(vec![
        (OsString::from("GIT_CONFIG_GLOBAL"), config.clone().into()),
        (
            OsString::from("GIT_CONFIG_SYSTEM"),
            OsString::from("/dev/null"),
        ),
    ]);
    let image = dir.0.join("red.png");
    std::fs::write(&image, png()).unwrap();
    let options = qa_sample::Options {
        parent: dir.0.clone(),
        folder: "qa".into(),
        image: Some(image),
    };

    let sample = qa_sample::create_sample(&options, &runner, &version).unwrap();
    assert!(sample.committed);
    assert_eq!(sample.path, dir.0.join("qa"));
    let root = &sample.path;

    // 최초 commit과 샘플 commit 두 개, 작업 트리는 깨끗합니다(cache·journal은 Git 밖).
    assert_eq!(
        git_output(root, &config, &["rev-list", "--count", "HEAD"]).trim(),
        "2"
    );
    assert_eq!(git_output(root, &config, &["status", "--porcelain"]), "");
    let tracked = git_output(root, &config, &["ls-files"]);
    assert!(tracked.lines().any(|l| l == "design/document.stellar.yaml"));
    assert!(tracked
        .lines()
        .any(|l| l == "design/assets/catalog.stellar.yaml"));
    assert!(tracked.lines().any(|l| l.starts_with("assets/")));
    assert!(!tracked.lines().any(|l| l.starts_with(".stellar/")));

    // 텍스트 원본이 Git 원본이고, 이미지 node가 catalog의 record를 가리킵니다.
    let files = read_source(root).unwrap().expect("텍스트 원본");
    let project = decode_source(&files).unwrap();
    let records = project.document.to_records().unwrap();
    let image_assets: Vec<_> = records
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            stellar_document::records::NodePayload::Image(image) => Some(image.asset.id()),
            _ => None,
        })
        .collect();
    assert_eq!(image_assets.len(), 2);
    for asset in image_assets {
        assert!(project.images.contains_key(&asset), "이미지 record 없음");
    }
    // 임시 이름 폴더는 남지 않습니다.
    let leftovers: Vec<_> = std::fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".creating-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}
