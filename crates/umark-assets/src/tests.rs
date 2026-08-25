use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{
    AttachmentCleanupOutcome, AttachmentError, AttachmentImportJob, AttachmentImportPlan,
    AttachmentImportRequest, AttachmentImportState, AttachmentMode, AttachmentMoveOutcome,
    AttachmentPolicy, DEFAULT_MAX_ASSET_BYTES, LinkStyle, NameStrategy, percent_decode_path,
};

static NEXT_SCRATCH_ID: AtomicU64 = AtomicU64::new(1);

struct ScratchDirectory {
    path: PathBuf,
}

impl ScratchDirectory {
    fn new(label: &str) -> Self {
        let id = NEXT_SCRATCH_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("umark-assets-{label}-{}-{id}", std::process::id()));
        fs::create_dir(&path)
            .unwrap_or_else(|error| panic!("failed to create scratch directory {path:?}: {error}"));
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn prepare_document_and_source(
    scratch: &ScratchDirectory,
    source_name: &str,
    bytes: &[u8],
) -> (PathBuf, PathBuf) {
    let document = scratch.path().join("document.md");
    let source_directory = scratch.path().join("incoming");
    fs::create_dir(&source_directory).unwrap_or_else(|error| {
        panic!("failed to create source directory {source_directory:?}: {error}")
    });
    fs::write(&document, b"# document\n")
        .unwrap_or_else(|error| panic!("failed to write document {document:?}: {error}"));
    let source = source_directory.join(source_name);
    fs::write(&source, bytes)
        .unwrap_or_else(|error| panic!("failed to write source {source:?}: {error}"));
    (document, source)
}

fn import(
    source: PathBuf,
    document: PathBuf,
    policy: AttachmentPolicy,
) -> Result<crate::AttachmentImportOutcome, AttachmentError> {
    let plan =
        AttachmentImportPlan::try_new(AttachmentImportRequest::new(source, document), policy)?;
    AttachmentImportJob::new(plan).run_blocking()
}

#[test]
fn default_copy_publishes_relative_markdown_and_retains_source() {
    let scratch = ScratchDirectory::new("copy");
    let (document, source) = prepare_document_and_source(&scratch, "image.PNG", b"png bytes");
    let mut outcome = import(source.clone(), document, AttachmentPolicy::default())
        .unwrap_or_else(|error| panic!("copy import failed: {error}"));

    assert_eq!(outcome.mode(), AttachmentMode::Copy);
    assert_eq!(outcome.state(), AttachmentImportState::Published);
    assert_eq!(outcome.markdown(), "![image](./assets/document/image.png)");
    assert_eq!(
        fs::read(outcome.target_path())
            .unwrap_or_else(|error| panic!("failed to read target: {error}")),
        b"png bytes"
    );
    assert!(source.exists());
    assert_eq!(
        outcome
            .finalize_after_markdown_commit_blocking()
            .unwrap_or_else(|error| panic!("copy finalize failed: {error}")),
        AttachmentMoveOutcome::NotMove
    );
    assert!(
        outcome.target_path().exists(),
        "Undo never deletes the asset"
    );
}

#[test]
fn move_deletes_exact_source_only_after_markdown_commit() {
    let scratch = ScratchDirectory::new("move");
    let (document, source) = prepare_document_and_source(&scratch, "photo.jpg", b"photo");
    let policy = AttachmentPolicy {
        mode: AttachmentMode::Move,
        ..AttachmentPolicy::default()
    };
    let mut outcome = import(source.clone(), document, policy)
        .unwrap_or_else(|error| panic!("move import failed: {error}"));
    assert!(source.exists(), "source must survive until Markdown commit");
    assert!(outcome.target_path().exists());
    assert_eq!(
        outcome
            .finalize_after_markdown_commit_blocking()
            .unwrap_or_else(|error| panic!("move finalize failed: {error}")),
        AttachmentMoveOutcome::SourceRemoved
    );
    assert!(!source.exists());
    assert!(outcome.target_path().exists());
}

#[test]
fn reference_validates_but_never_copies_or_deletes() {
    let scratch = ScratchDirectory::new("reference");
    let (document, source) = prepare_document_and_source(&scratch, "referenced.png", b"image");
    let policy = AttachmentPolicy {
        mode: AttachmentMode::Reference,
        ..AttachmentPolicy::default()
    };
    let mut outcome = import(source.clone(), document, policy)
        .unwrap_or_else(|error| panic!("reference import failed: {error}"));
    assert_eq!(outcome.state(), AttachmentImportState::Referenced);
    assert_eq!(outcome.target_path(), source);
    assert!(outcome.created_identity().is_none());
    assert!(outcome.markdown_destination().starts_with("./incoming/"));
    assert_eq!(
        outcome.cleanup_after_transaction_failure_blocking(),
        AttachmentCleanupOutcome::NothingCreated
    );
    assert!(source.exists());
}

#[test]
fn collision_suffixes_start_at_two_and_never_overwrite() {
    let scratch = ScratchDirectory::new("collision");
    let (document, source) = prepare_document_and_source(&scratch, "image.png", b"first");
    let first = import(
        source.clone(),
        document.clone(),
        AttachmentPolicy::default(),
    )
    .unwrap_or_else(|error| panic!("first import failed: {error}"));
    fs::write(&source, b"second")
        .unwrap_or_else(|error| panic!("failed to change source: {error}"));
    let second = import(source, document, AttachmentPolicy::default())
        .unwrap_or_else(|error| panic!("second import failed: {error}"));
    assert_eq!(
        first.target_path().file_name(),
        Some(std::ffi::OsStr::new("image.png"))
    );
    assert_eq!(
        second.target_path().file_name(),
        Some(std::ffi::OsStr::new("image-2.png"))
    );
    assert_eq!(
        fs::read(first.target_path())
            .unwrap_or_else(|error| panic!("failed to read first target: {error}")),
        b"first"
    );
    assert_eq!(
        fs::read(second.target_path())
            .unwrap_or_else(|error| panic!("failed to read second target: {error}")),
        b"second"
    );
}

#[test]
fn unicode_space_emoji_name_and_alt_survive_with_lowercase_ascii_extension() {
    let scratch = ScratchDirectory::new("unicode");
    let (document, source) = prepare_document_and_source(&scratch, "中文 😀 image.PnG", b"unicode");
    let outcome = import(source, document, AttachmentPolicy::default())
        .unwrap_or_else(|error| panic!("Unicode import failed: {error}"));
    assert_eq!(
        outcome.target_path().file_name(),
        Some(std::ffi::OsStr::new("中文 😀 image.png"))
    );
    assert_eq!(
        outcome.markdown(),
        "![中文 😀 image](./assets/document/中文%20😀%20image.png)"
    );
    assert_eq!(
        percent_decode_path(outcome.markdown_destination())
            .unwrap_or_else(|error| panic!("destination decode failed: {error}")),
        PathBuf::from("./assets/document/中文 😀 image.png")
    );
}

#[test]
fn exact_ten_mib_is_accepted_and_one_byte_more_is_rejected() {
    let scratch = ScratchDirectory::new("size-limit");
    let (document, source) = prepare_document_and_source(&scratch, "large.png", b"");
    File::options()
        .write(true)
        .open(&source)
        .and_then(|file| file.set_len(DEFAULT_MAX_ASSET_BYTES))
        .unwrap_or_else(|error| panic!("failed to create 10 MiB source: {error}"));
    let accepted = import(
        source.clone(),
        document.clone(),
        AttachmentPolicy::default(),
    )
    .unwrap_or_else(|error| panic!("exact 10 MiB import failed: {error}"));
    assert_eq!(
        fs::metadata(accepted.target_path())
            .unwrap_or_else(|error| panic!("failed to inspect 10 MiB target: {error}"))
            .len(),
        DEFAULT_MAX_ASSET_BYTES
    );
    File::options()
        .write(true)
        .open(&source)
        .and_then(|file| file.set_len(DEFAULT_MAX_ASSET_BYTES + 1))
        .unwrap_or_else(|error| panic!("failed to grow source: {error}"));
    assert!(matches!(
        import(source, document, AttachmentPolicy::default()),
        Err(AttachmentError::TooLarge {
            actual_bytes,
            max_bytes: DEFAULT_MAX_ASSET_BYTES
        }) if actual_bytes == DEFAULT_MAX_ASSET_BYTES + 1
    ));
}

#[test]
fn traversal_and_unknown_template_placeholders_are_rejected_before_io() {
    let scratch = ScratchDirectory::new("traversal");
    let (document, source) = prepare_document_and_source(&scratch, "image.png", b"image");
    for directory_template in ["../outside", "/tmp/assets", "assets/${workspace}"] {
        let policy = AttachmentPolicy {
            directory_template: directory_template.to_owned(),
            ..AttachmentPolicy::default()
        };
        let result = AttachmentImportPlan::try_new(
            AttachmentImportRequest::new(source.clone(), document.clone()),
            policy,
        );
        assert!(result.is_err(), "template must fail: {directory_template}");
    }
    assert!(!scratch.path().join("outside").exists());
}

#[cfg(unix)]
#[test]
fn source_and_destination_symlinks_are_rejected() {
    use std::os::unix::fs::symlink;

    let scratch = ScratchDirectory::new("symlink");
    let (document, source) = prepare_document_and_source(&scratch, "real.png", b"image");
    let source_link = scratch.path().join("incoming/link.png");
    symlink(&source, &source_link)
        .unwrap_or_else(|error| panic!("failed to create source symlink: {error}"));
    assert!(matches!(
        import(source_link, document.clone(), AttachmentPolicy::default()),
        Err(AttachmentError::SymbolicLink { role: "source", .. })
    ));

    let outside = scratch.path().join("outside");
    fs::create_dir(&outside)
        .unwrap_or_else(|error| panic!("failed to create outside directory: {error}"));
    symlink(&outside, scratch.path().join("assets"))
        .unwrap_or_else(|error| panic!("failed to create destination symlink: {error}"));
    assert!(matches!(
        import(source, document, AttachmentPolicy::default()),
        Err(AttachmentError::SymbolicLink {
            role: "destination directory",
            ..
        })
    ));
}

#[test]
fn transaction_failure_removes_only_the_exact_published_file() {
    let scratch = ScratchDirectory::new("transaction-cleanup");
    let (document, source) = prepare_document_and_source(&scratch, "image.png", b"image");
    let mut outcome = import(source, document, AttachmentPolicy::default())
        .unwrap_or_else(|error| panic!("import failed: {error}"));
    let target = outcome.target_path().to_path_buf();
    assert_eq!(
        outcome.cleanup_after_transaction_failure_blocking(),
        AttachmentCleanupOutcome::Cleaned
    );
    assert_eq!(outcome.state(), AttachmentImportState::RolledBack);
    assert!(!target.exists());
}

#[test]
fn replacement_at_published_path_is_preserved_and_records_orphan_diagnostic() {
    let scratch = ScratchDirectory::new("orphan");
    let (document, source) = prepare_document_and_source(&scratch, "image.png", b"image");
    let mut outcome = import(source, document, AttachmentPolicy::default())
        .unwrap_or_else(|error| panic!("import failed: {error}"));
    let target = outcome.target_path().to_path_buf();
    let displaced = target.with_extension("displaced");
    fs::rename(&target, &displaced)
        .unwrap_or_else(|error| panic!("failed to displace target: {error}"));
    fs::write(&target, b"replacement")
        .unwrap_or_else(|error| panic!("failed to install replacement: {error}"));

    let cleanup = outcome.cleanup_after_transaction_failure_blocking();
    assert!(matches!(cleanup, AttachmentCleanupOutcome::Orphan(_)));
    assert_eq!(outcome.orphan_diagnostics().len(), 1);
    assert_eq!(
        fs::read(&target).unwrap_or_else(|error| panic!("failed to read replacement: {error}")),
        b"replacement"
    );
    assert_eq!(
        fs::read(&displaced)
            .unwrap_or_else(|error| panic!("failed to read displaced target: {error}")),
        b"image"
    );
}

#[test]
fn content_hash_and_absolute_link_strategies_are_deterministic() {
    let scratch = ScratchDirectory::new("strategies");
    let (document, source) = prepare_document_and_source(&scratch, "hello.TxT", b"hello");
    let policy = AttachmentPolicy {
        link_style: LinkStyle::Absolute,
        name_strategy: NameStrategy::ContentHash,
        ..AttachmentPolicy::default()
    };
    let outcome = import(source, document, policy)
        .unwrap_or_else(|error| panic!("hash import failed: {error}"));
    assert_eq!(
        outcome.target_path().file_name(),
        Some(std::ffi::OsStr::new(
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824.txt"
        ))
    );
    assert!(outcome.markdown_destination().starts_with('/'));
}

#[test]
fn encoded_clipboard_bytes_use_the_same_bounded_publish_lane_without_debugging_bytes() {
    let scratch = ScratchDirectory::new("encoded-bytes");
    let document = scratch.path().join("clipboard.md");
    fs::write(&document, b"# clipboard\n")
        .unwrap_or_else(|error| panic!("failed to write document: {error}"));
    let request = AttachmentImportRequest::from_encoded_bytes(
        b"public GPUI image bytes".to_vec(),
        "pasted-image.TIFF",
        document,
    );
    let debug = format!("{request:?}");
    assert!(!debug.contains("112, 117, 98"));
    assert!(debug.contains("byte_len"));
    let plan = AttachmentImportPlan::try_new(request, AttachmentPolicy::default())
        .unwrap_or_else(|error| panic!("encoded-byte plan failed: {error}"));
    let mut outcome = AttachmentImportJob::new(plan)
        .run_blocking()
        .unwrap_or_else(|error| panic!("encoded-byte import failed: {error}"));
    assert_eq!(
        outcome.target_path().file_name(),
        Some(std::ffi::OsStr::new("pasted-image.tiff"))
    );
    assert_eq!(
        fs::read(outcome.target_path())
            .unwrap_or_else(|error| panic!("failed to read encoded-byte target: {error}")),
        b"public GPUI image bytes"
    );
    assert_eq!(
        outcome
            .finalize_after_markdown_commit_blocking()
            .unwrap_or_else(|error| panic!("encoded-byte finalize failed: {error}")),
        AttachmentMoveOutcome::NotMove
    );
}
