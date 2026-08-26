use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{
    AttachmentCleanupOutcome, AttachmentError, AttachmentImportJob, AttachmentImportPlan,
    AttachmentImportRequest, AttachmentImportState, AttachmentMode, AttachmentMoveOutcome,
    AttachmentPolicy, DEFAULT_MAX_ASSET_BYTES, LinkStyle, NameStrategy,
    TemporaryAttachmentImportJob, TemporaryAttachmentMigrationJob,
    TemporaryAttachmentSessionDirectory, TemporaryAttachmentSessionId, percent_decode_path,
    resolve_temporary_uri_blocking,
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
        let path = fs::canonicalize(&path).unwrap_or_else(|error| {
            panic!("failed to canonicalize scratch directory {path:?}: {error}")
        });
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
#[ignore = "run through scripts/run-stability-soak.sh"]
fn attachment_import_soak_is_bounded_and_collision_free() {
    let seed = std::env::var("UMARK_SOAK_SEED")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0x554d_4152_4b14_0003);
    let scratch = ScratchDirectory::new("import-soak");
    let document = scratch.path().join("document.md");
    let incoming = scratch.path().join("incoming");
    fs::create_dir(&incoming).unwrap_or_else(|error| panic!("create incoming: {error}"));
    fs::write(&document, "# soak\n").unwrap_or_else(|error| panic!("write document: {error}"));

    for cycle in 0..100 {
        let source = incoming.join(format!("image-{cycle}-中文-😀.PNG"));
        let payload = format!("seed={seed} cycle={cycle}");
        fs::write(&source, payload.as_bytes())
            .unwrap_or_else(|error| panic!("write source {cycle}: {error}"));
        let mode = match cycle % 3 {
            0 => AttachmentMode::Copy,
            1 => AttachmentMode::Move,
            _ => AttachmentMode::Reference,
        };
        let mut outcome = import(
            source.clone(),
            document.clone(),
            AttachmentPolicy {
                mode,
                ..AttachmentPolicy::default()
            },
        )
        .unwrap_or_else(|error| panic!("seed={seed} cycle={cycle}: {error}"));
        assert!(outcome.markdown().contains("中文-😀"));
        outcome
            .finalize_after_markdown_commit_blocking()
            .unwrap_or_else(|error| panic!("seed={seed} finalize={cycle}: {error}"));
        assert!(outcome.target_path().is_file());
        let published_bytes = outcome
            .target_path()
            .metadata()
            .unwrap_or_else(|error| panic!("inspect published {cycle}: {error}"))
            .len();
        assert_eq!(published_bytes, payload.len() as u64);
        if mode == AttachmentMode::Move {
            assert!(!source.exists());
        }
    }
    eprintln!("AttachmentSoakF1 seed={seed} imports=100 modes=copy-move-reference");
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

fn temporary_session_id(fill: char) -> TemporaryAttachmentSessionId {
    TemporaryAttachmentSessionId::try_new(std::iter::repeat_n(fill, 64).collect::<String>())
        .unwrap_or_else(|error| panic!("temporary session identity failed: {error}"))
}

#[test]
fn untitled_attachment_survives_recovery_reopen_and_resolves_without_state_json() {
    let scratch = ScratchDirectory::new("temporary-recovery");
    let root = scratch.path().join("TemporaryAttachments");
    let source = scratch.path().join("恢复 😀.PNG");
    fs::write(&source, b"image").unwrap_or_else(|error| panic!("failed to write source: {error}"));
    let session_id = temporary_session_id('a');
    let request = AttachmentImportRequest::new(source, scratch.path().join("Untitled.md"));
    let mut outcome = TemporaryAttachmentImportJob::new(
        request,
        root.clone(),
        session_id.clone(),
        AttachmentPolicy::default(),
    )
    .run_blocking()
    .unwrap_or_else(|error| panic!("temporary import failed: {error}"));
    let uri = outcome.attachment().markdown_uri();
    assert!(outcome.markdown().contains(&uri));

    let reopened = resolve_temporary_uri_blocking(&root, &uri)
        .unwrap_or_else(|error| panic!("Recovery reopen failed: {error}"));
    assert_eq!(
        fs::read(reopened.path())
            .unwrap_or_else(|error| panic!("failed to read reopened image: {error}")),
        b"image"
    );
    assert_eq!(reopened.session_id(), &session_id);
    assert!(outcome.finalize_after_markdown_commit_blocking().is_ok());
}

#[test]
fn first_save_migration_replaces_every_internal_uri_then_removes_exact_session() {
    let scratch = ScratchDirectory::new("temporary-migrate");
    let root = scratch.path().join("TemporaryAttachments");
    let source = scratch.path().join("incoming.png");
    fs::write(&source, b"image").unwrap_or_else(|error| panic!("failed to write source: {error}"));
    let session_id = temporary_session_id('b');
    let request = AttachmentImportRequest::new(source, scratch.path().join("Untitled.md"));
    let mut imported = TemporaryAttachmentImportJob::new(
        request,
        root.clone(),
        session_id.clone(),
        AttachmentPolicy::default(),
    )
    .run_blocking()
    .unwrap_or_else(|error| panic!("temporary import failed: {error}"));
    imported
        .finalize_after_markdown_commit_blocking()
        .unwrap_or_else(|error| panic!("temporary commit failed: {error}"));
    let markdown = format!("# Untitled\n{}\n", imported.markdown());
    let target = scratch.path().join("Saved.md");
    let mut migration = TemporaryAttachmentMigrationJob::new(
        root,
        session_id,
        target.clone(),
        markdown.clone(),
        AttachmentPolicy::default(),
    )
    .run_blocking()
    .unwrap_or_else(|error| panic!("migration failed: {error}"));
    assert_eq!(migration.replacements().len(), 1);
    let replacement = &migration.replacements()[0];
    let mut saved_markdown = markdown;
    saved_markdown.replace_range(replacement.range.clone(), &replacement.destination);
    assert!(!saved_markdown.contains("umark-temp-asset://"));
    assert!(saved_markdown.contains("./assets/Saved/incoming.png"));
    fs::write(&target, saved_markdown)
        .unwrap_or_else(|error| panic!("failed to mimic atomic Markdown save: {error}"));
    assert_eq!(
        fs::read(scratch.path().join("assets/Saved/incoming.png"))
            .unwrap_or_else(|error| panic!("failed to read migrated image: {error}")),
        b"image"
    );
    migration
        .finalize_after_save_blocking()
        .unwrap_or_else(|error| panic!("migration finalization failed: {error}"));
    assert!(!imported.directory().path().exists());
}

#[test]
fn migration_failure_cleans_only_final_publications_and_keeps_temporary_session() {
    let scratch = ScratchDirectory::new("temporary-migrate-failure");
    let root = scratch.path().join("TemporaryAttachments");
    let session_id = temporary_session_id('c');
    let mut fragments = Vec::new();
    let mut paths = Vec::new();
    for name in ["one.png", "two.png"] {
        let source = scratch.path().join(name);
        fs::write(&source, name.as_bytes())
            .unwrap_or_else(|error| panic!("failed to write source: {error}"));
        let request = AttachmentImportRequest::new(source, scratch.path().join("Untitled.md"));
        let mut imported = TemporaryAttachmentImportJob::new(
            request,
            root.clone(),
            session_id.clone(),
            AttachmentPolicy::default(),
        )
        .run_blocking()
        .unwrap_or_else(|error| panic!("temporary import failed: {error}"));
        fragments.push(imported.markdown().to_owned());
        paths.push(imported.attachment().path().to_path_buf());
        imported
            .finalize_after_markdown_commit_blocking()
            .unwrap_or_else(|error| panic!("temporary commit failed: {error}"));
    }
    fs::remove_file(&paths[1])
        .unwrap_or_else(|error| panic!("failed to create migration failure: {error}"));
    let target = scratch.path().join("Saved.md");
    let error = match TemporaryAttachmentMigrationJob::new(
        root.clone(),
        session_id.clone(),
        target,
        fragments.join("\n"),
        AttachmentPolicy::default(),
    )
    .run_blocking()
    {
        Ok(_) => panic!("missing second temporary file must fail the complete migration"),
        Err(error) => error,
    };
    assert!(error.orphans.is_empty());
    assert!(
        paths[0].exists(),
        "recoverable temporary source must remain"
    );
    let published = scratch.path().join("assets/Saved/one.png");
    assert!(
        !published.exists(),
        "first final publication must roll back"
    );
    assert!(
        TemporaryAttachmentSessionDirectory::open_blocking(&root, session_id).is_ok(),
        "failure must not create or remove the Recovery session"
    );
}

#[test]
fn temporary_reference_and_move_preserve_their_commit_boundaries() {
    let scratch = ScratchDirectory::new("temporary-modes");
    let root = scratch.path().join("TemporaryAttachments");
    for (index, mode) in [AttachmentMode::Reference, AttachmentMode::Move]
        .into_iter()
        .enumerate()
    {
        let source = scratch.path().join(format!("mode-{index}.png"));
        fs::write(&source, b"image")
            .unwrap_or_else(|error| panic!("failed to write source: {error}"));
        let session_id = temporary_session_id(if index == 0 { 'd' } else { 'e' });
        let policy = AttachmentPolicy {
            mode,
            ..AttachmentPolicy::default()
        };
        let request =
            AttachmentImportRequest::new(source.clone(), scratch.path().join("Untitled.md"));
        let mut imported = TemporaryAttachmentImportJob::new(
            request,
            root.clone(),
            session_id.clone(),
            policy.clone(),
        )
        .run_blocking()
        .unwrap_or_else(|error| panic!("temporary {mode:?} import failed: {error}"));
        assert!(source.exists(), "source deletion waits for Markdown commit");
        imported
            .finalize_after_markdown_commit_blocking()
            .unwrap_or_else(|error| panic!("temporary {mode:?} commit failed: {error}"));
        assert_eq!(source.exists(), mode == AttachmentMode::Reference);
        let mut migration = TemporaryAttachmentMigrationJob::new(
            root.clone(),
            session_id,
            scratch.path().join(format!("Saved-{index}.md")),
            imported.markdown().to_owned(),
            policy,
        )
        .run_blocking()
        .unwrap_or_else(|error| panic!("temporary {mode:?} migration failed: {error}"));
        migration
            .finalize_after_save_blocking()
            .unwrap_or_else(|error| panic!("temporary {mode:?} finalize failed: {error}"));
    }
}

#[test]
fn discarded_untitled_cleanup_rejects_session_directory_replacement() {
    let scratch = ScratchDirectory::new("temporary-cleanup-identity");
    let root = scratch.path().join("TemporaryAttachments");
    let session_id = temporary_session_id('f');
    let directory = TemporaryAttachmentSessionDirectory::prepare_blocking(&root, session_id)
        .unwrap_or_else(|error| panic!("session preparation failed: {error}"));
    fs::write(directory.path().join("image.png"), b"original")
        .unwrap_or_else(|error| panic!("failed to write original: {error}"));
    let displaced = scratch.path().join("displaced-session");
    fs::rename(directory.path(), &displaced)
        .unwrap_or_else(|error| panic!("failed to displace session: {error}"));
    fs::create_dir(directory.path())
        .unwrap_or_else(|error| panic!("failed to create replacement: {error}"));
    fs::write(directory.path().join("replacement.png"), b"replacement")
        .unwrap_or_else(|error| panic!("failed to write replacement: {error}"));

    assert!(directory.cleanup_blocking().is_err());
    assert_eq!(
        fs::read(directory.path().join("replacement.png"))
            .unwrap_or_else(|error| panic!("failed to read replacement: {error}")),
        b"replacement"
    );
    assert_eq!(
        fs::read(displaced.join("image.png"))
            .unwrap_or_else(|error| panic!("failed to read displaced original: {error}")),
        b"original"
    );
}
