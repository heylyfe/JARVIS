mod common;

use common::test_vault;
use notepad::fake::FakeFs;
use notepad::fs::FsBackend;
use notepad::vault::Date;
use std::path::Path;
use std::sync::Arc;

fn seed_vault(fs: &Arc<FakeFs>) {
    fs.put_file_direct(
        Path::new("/v/Alpha.md"),
        b"---\ntitle: Alpha Note\ntags: [project, rust]\n---\n# Alpha\n\nBody about rust and editing. See [[Beta]].\n",
    );
    fs.put_file_direct(
        Path::new("/v/Beta.md"),
        b"# Beta\n\n#project #notes\n\nLinks back to [[Alpha]] and [[Gamma]].\n",
    );
    fs.put_file_direct(
        Path::new("/v/Sub/Gamma.md"),
        b"# Gamma\n\nNo links here. Keywords: rust rust rust.\n",
    );
}

#[test]
fn index_rebuild_equals_incremental_updates() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    let rebuilt = vault.index().clone();

    // Build the same vault incrementally through the write path.
    let fs2 = Arc::new(FakeFs::new());
    let mut vault2 = test_vault(&fs2, "/v", "/cache");
    vault2.create_note("Alpha.md", "---\ntitle: Alpha Note\ntags: [project, rust]\n---\n# Alpha\n\nBody about rust and editing. See [[Beta]].\n").unwrap();
    vault2
        .create_note(
            "Beta.md",
            "# Beta\n\n#project #notes\n\nLinks back to [[Alpha]] and [[Gamma]].\n",
        )
        .unwrap();
    vault2
        .create_note(
            "Sub/Gamma.md",
            "# Gamma\n\nNo links here. Keywords: rust rust rust.\n",
        )
        .unwrap();

    // modified_ms depends on write order/clock, so normalize it away; every
    // other field (content hash, length, title, tags, links, full-text
    // postings) must be identical.
    fn normalized(index: &notepad::vault::VaultIndex) -> notepad::vault::VaultIndex {
        let mut clone = index.clone();
        for note in clone.notes.values_mut() {
            note.modified_ms = 0;
        }
        clone
    }
    assert_eq!(normalized(&rebuilt).notes, normalized(vault2.index()).notes);
    assert_eq!(rebuilt.fulltext, vault2.index().fulltext);

    // And a fresh rebuild of the incremental vault matches too.
    vault2.rebuild_index().unwrap();
    assert_eq!(normalized(&rebuilt).notes, normalized(vault2.index()).notes);
    assert_eq!(rebuilt.fulltext, vault2.index().fulltext);
}

#[test]
fn deleting_cache_rebuilds_from_plain_files() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    assert_eq!(vault.notes().len(), 3);
    // Delete the cache: the vault files are untouched.
    fs.remove_file(Path::new("/cache/index.json")).unwrap();
    assert!(!fs.exists(Path::new("/cache/index.json")));
    let vault2 = test_vault(&fs, "/v", "/cache");
    assert_eq!(vault2.notes().len(), 3);
    assert!(vault2.note("Alpha.md").is_some());
    // Vault files were never modified by indexing.
    assert!(fs
        .read_all(Path::new("/v/Alpha.md"))
        .unwrap()
        .starts_with(b"---\ntitle:"));
}

#[test]
fn frontmatter_properties_and_tags() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    let alpha = vault.note("Alpha.md").unwrap();
    assert_eq!(alpha.title, "Alpha Note");
    assert_eq!(
        alpha.properties.get("title").map(|s| s.as_str()),
        Some("Alpha Note")
    );
    assert!(alpha.tags.iter().any(|t| t == "project"));
    assert!(alpha.tags.iter().any(|t| t == "rust"));
    let beta = vault.note("Beta.md").unwrap();
    assert!(beta.tags.iter().any(|t| t == "project"));
    assert!(beta.tags.iter().any(|t| t == "notes"));
}

#[test]
fn frontmatter_block_list_tags() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(
        Path::new("/v/List.md"),
        b"---\ntags:\n  - one\n  - two\n---\n# List\n",
    );
    let vault = test_vault(&fs, "/v", "/cache");
    let note = vault.note("List.md").unwrap();
    assert!(note.tags.iter().any(|t| t == "one"));
    assert!(note.tags.iter().any(|t| t == "two"));
}

#[test]
fn title_falls_back_to_heading_then_stem() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Heading.md"), b"# My Heading\n\ntext\n");
    fs.put_file_direct(Path::new("/v/Plain.md"), b"no heading here\n");
    let vault = test_vault(&fs, "/v", "/cache");
    assert_eq!(vault.note("Heading.md").unwrap().title, "My Heading");
    assert_eq!(vault.note("Plain.md").unwrap().title, "Plain");
}

#[test]
fn fulltext_search_and_semantics_and_ranking() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    // Single term.
    let hits = vault.search("rust").unwrap();
    assert_eq!(hits.len(), 2); // Alpha and Gamma
                               // Gamma mentions rust 3 times, Alpha once: Gamma ranks first.
    assert_eq!(hits[0].rel_path, "Sub/Gamma.md");
    // AND semantics.
    let hits = vault.search("rust editing").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "Alpha.md");
    assert!(!hits[0].snippet.is_empty());
    // No match.
    assert!(vault.search("nonexistent").unwrap().is_empty());
}

#[test]
fn fulltext_index_updates_incrementally() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let mut vault = test_vault(&fs, "/v", "/cache");
    assert_eq!(vault.search("zebra").unwrap().len(), 0);
    vault
        .write_note("Beta.md", "# Beta\n\nnow about zebra stripes\n")
        .unwrap();
    let hits = vault.search("zebra").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "Beta.md");
    // Old terms are gone from Beta; only Gamma.md still matches "gamma".
    let gamma_hits = vault.search("gamma").unwrap();
    assert_eq!(gamma_hits.len(), 1);
    assert_eq!(gamma_hits[0].rel_path, "Sub/Gamma.md");
}

#[test]
fn quick_switcher_fuzzy_ranking() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    let picks = vault.quick_switch("alp");
    assert_eq!(picks.first().unwrap().rel_path, "Alpha.md");
    let picks = vault.quick_switch("gm"); // subsequence of Gamma
    assert_eq!(picks.first().unwrap().rel_path, "Sub/Gamma.md");
    assert!(vault.quick_switch("zzzz").is_empty());
    // Empty query lists everything.
    assert_eq!(vault.quick_switch("").len(), 3);
}

#[test]
fn tags_index_and_lookup() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    let tags = vault.tags();
    assert!(tags.contains_key("project"));
    let mut notes = vault.notes_with_tag("project");
    notes.sort();
    assert_eq!(notes, vec!["Alpha.md", "Beta.md"]);
}

#[test]
fn graph_data_model_and_list() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    let graph = vault.graph();
    assert_eq!(graph.nodes.len(), 3);
    // Alpha -> Beta, Beta -> Alpha and Beta -> Gamma.
    assert!(graph
        .links
        .iter()
        .any(|l| l.from == "Alpha.md" && l.to == "Beta.md"));
    assert!(graph
        .links
        .iter()
        .any(|l| l.from == "Beta.md" && l.to == "Alpha.md"));
    assert!(graph
        .links
        .iter()
        .any(|l| l.from == "Beta.md" && l.to == "Sub/Gamma.md"));
    let list = vault.graph_list().join("\n");
    assert!(list.contains("Alpha Note"));
    assert!(list.contains("backlink"));
}

#[test]
fn resolve_link_by_stem_case_insensitive() {
    let fs = Arc::new(FakeFs::new());
    seed_vault(&fs);
    let vault = test_vault(&fs, "/v", "/cache");
    assert_eq!(vault.resolve_link("alpha"), Some("Alpha.md".to_string()));
    assert_eq!(
        vault.resolve_link("Beta#Section"),
        Some("Beta.md".to_string())
    );
    assert_eq!(
        vault.resolve_link("Sub/Gamma"),
        Some("Sub/Gamma.md".to_string())
    );
    assert_eq!(vault.resolve_link("nope"), None);
}

#[test]
fn create_note_never_overwrites_and_write_note_requires_existence() {
    let fs = Arc::new(FakeFs::new());
    let mut vault = test_vault(&fs, "/v", "/cache");
    vault.create_note("New.md", "# New\n").unwrap();
    assert!(matches!(
        vault.create_note("New.md", "other"),
        Err(notepad::vault::VaultError::AlreadyExists(_))
    ));
    assert_eq!(fs.read_all(Path::new("/v/New.md")).unwrap(), b"# New\n");
    assert!(matches!(
        vault.write_note("Missing.md", "x"),
        Err(notepad::vault::VaultError::NotFound(_))
    ));
}

#[test]
fn daily_note_creates_from_template_and_never_overwrites() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(
        Path::new("/v/Templates/Daily.md"),
        b"# {{date}}\n\nYesterday: {{yesterday}}\nTomorrow: {{tomorrow}}\n",
    );
    let mut vault = test_vault(&fs, "/v", "/cache");
    let date = Date::from_ymd(2026, 12, 21).unwrap();
    let rel = vault.daily_note(&date).unwrap();
    assert_eq!(rel, "Daily/2026-12-21.md");
    let text = fs.read_all(Path::new("/v/Daily/2026-12-21.md")).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("# 2026-12-21"));
    assert!(text.contains("Yesterday: 2026-12-20"));
    assert!(text.contains("Tomorrow: 2026-12-22"));
    // Second call opens the existing note without overwriting.
    fs.put_file_direct(Path::new("/v/Daily/2026-12-21.md"), b"# edited by user\n");
    let rel2 = vault.daily_note(&date).unwrap();
    assert_eq!(rel2, rel);
    assert_eq!(
        fs.read_all(Path::new("/v/Daily/2026-12-21.md")).unwrap(),
        b"# edited by user\n"
    );
}

#[test]
fn daily_note_default_skeleton_without_template() {
    let fs = Arc::new(FakeFs::new());
    let mut vault = test_vault(&fs, "/v", "/cache");
    let date = Date::from_ymd(2026, 1, 5).unwrap();
    let rel = vault.daily_note(&date).unwrap();
    let text =
        String::from_utf8(fs.read_all(Path::new("/v/Daily/2026-01-05.md")).unwrap()).unwrap();
    assert_eq!(text, "# 2026-01-05\n\n");
    assert!(vault.note(&rel).is_some());
}

#[test]
fn date_math_handles_month_and_year_boundaries() {
    let date = Date::from_ymd(2026, 1, 1).unwrap();
    assert_eq!(date.add_days(-1).iso(), "2025-12-31");
    let date = Date::from_ymd(2026, 3, 1).unwrap();
    assert_eq!(date.add_days(-1).iso(), "2026-02-28"); // 2026 not a leap year
    let date = Date::from_ymd(2024, 3, 1).unwrap();
    assert_eq!(date.add_days(-1).iso(), "2024-02-29"); // leap year
    assert_eq!(Date::parse_iso("2026-12-21").unwrap().iso(), "2026-12-21");
    assert!(Date::from_ymd(2026, 2, 30).is_err());
    assert!(Date::parse_iso("not-a-date").is_err());
}

#[test]
fn templates_listing_and_substitution() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(
        Path::new("/v/Templates/Meeting.md"),
        b"# Meeting {{date}} at {{time}}\n",
    );
    fs.put_file_direct(Path::new("/v/Templates/Daily.md"), b"# {{date}}\n");
    let vault = test_vault(&fs, "/v", "/cache");
    let mut templates = vault.templates().unwrap();
    templates.sort();
    assert_eq!(templates, vec!["Daily", "Meeting"]);
    let date = Date::from_ymd(2026, 12, 21).unwrap();
    let rendered = vault.render_template("Meeting", &date).unwrap();
    assert!(rendered.contains("# Meeting 2026-12-21 at "));
}

#[test]
fn attach_file_copies_into_attachments_without_overwrite() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/outside/pic.png"), b"PNG-BYTES");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let link = vault.attach_file(Path::new("/outside/pic.png")).unwrap();
    assert_eq!(link, "![[pic.png]]");
    assert_eq!(
        fs.read_all(Path::new("/v/Attachments/pic.png")).unwrap(),
        b"PNG-BYTES"
    );
    // Source untouched.
    assert_eq!(
        fs.read_all(Path::new("/outside/pic.png")).unwrap(),
        b"PNG-BYTES"
    );
    // Second attach of a different file with the same name gets a suffix.
    fs.put_file_direct(Path::new("/elsewhere/pic.png"), b"OTHER");
    let link2 = vault.attach_file(Path::new("/elsewhere/pic.png")).unwrap();
    assert_eq!(link2, "![[pic-2.png]]");
    assert_eq!(
        fs.read_all(Path::new("/v/Attachments/pic.png")).unwrap(),
        b"PNG-BYTES"
    );
    assert_eq!(
        fs.read_all(Path::new("/v/Attachments/pic-2.png")).unwrap(),
        b"OTHER"
    );
}

#[test]
fn append_to_note_is_atomic_and_indexed() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Note.md"), b"# Note\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    vault.append_to_note("Note.md", "appended line").unwrap();
    let text = String::from_utf8(fs.read_all(Path::new("/v/Note.md")).unwrap()).unwrap();
    assert_eq!(text, "# Note\nappended line");
    assert_eq!(vault.search("appended").unwrap().len(), 1);
}

#[test]
fn hidden_files_are_not_indexed() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Visible.md"), b"# Visible\n");
    fs.put_file_direct(Path::new("/v/.hidden.md"), b"# Hidden\n");
    fs.put_file_direct(Path::new("/v/.obsidian/config.md"), b"# Config\n");
    let vault = test_vault(&fs, "/v", "/cache");
    assert_eq!(vault.notes().len(), 1);
    assert!(vault.note("Visible.md").is_some());
}

#[test]
fn a_note_that_is_not_text_does_not_keep_the_vault_closed() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Good.md"), b"# Good\n");
    fs.put_file_direct(Path::new("/v/Old.md"), b"caf\xe9");
    let mut vault = test_vault(&fs, "/v", "/cache");
    assert_eq!(vault.notes().len(), 1);
    assert_eq!(vault.poll_external_changes().unwrap(), []);
    fs.put_file_direct(Path::new("/v/Old.md"), "café".as_bytes());
    assert_eq!(vault.poll_external_changes().unwrap().len(), 1);
    assert_eq!(vault.notes().len(), 2);
}
