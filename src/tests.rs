//! Integration tests for indexing, metadata and search.

use crate::db::{compose, path_key, Db, Scope, SortKey};
use crate::query::Filter;
use crate::scan::scan_root;
use std::fs;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

fn setup() -> (tempfile::TempDir, tempfile::TempDir, Db, String) {
    let data = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let root = files.path();
    fs::create_dir_all(root.join("photos/2024")).unwrap();
    fs::write(root.join("photos/2024/beach.jpg"), b"x").unwrap();
    fs::write(root.join("photos/2024/mountain.png"), b"xx").unwrap();
    fs::write(root.join("photos/notes.txt"), b"hello").unwrap();
    fs::write(root.join("report.pdf"), b"pdf").unwrap();
    fs::write(root.join(".hidden"), b"h").unwrap();
    let db = Db::open_in(data.path()).unwrap();
    let key = path_key(root);
    db.add_root(root).unwrap();
    scan_root(&db.path, &key, None).unwrap();
    (data, files, db, key)
}

fn names(db: &Db, scope: &Scope, q: &str) -> Vec<String> {
    let mut v: Vec<String> = db
        .search(scope, &Filter::parse(q), SortKey::Name, false, 1000)
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    v.sort();
    v
}

fn id_of(db: &Db, name: &str) -> i64 {
    db.search(&Scope::All, &Filter::default(), SortKey::Name, false, 1000)
        .unwrap()
        .into_iter()
        .find(|r| r.name == name)
        .unwrap()
        .id
}

#[test]
fn scan_indexes_files_and_skips_hidden() {
    let (_d, _f, db, _root) = setup();
    assert_eq!(
        names(&db, &Scope::All, ""),
        vec![
            "2024",
            "beach.jpg",
            "mountain.png",
            "notes.txt",
            "photos",
            "report.pdf"
        ]
    );
}

#[test]
fn folder_scope_direct_and_recursive() {
    let (_d, _f, db, root) = setup();
    let photos = path_key(&Path::new(&root).join("photos"));
    let direct = Scope::Folder {
        path: photos.clone(),
        recursive: false,
    };
    assert_eq!(names(&db, &direct, ""), vec!["2024", "notes.txt"]);
    let rec = Scope::Folder {
        path: photos,
        recursive: true,
    };
    assert_eq!(
        names(&db, &rec, "is:file"),
        vec!["beach.jpg", "mountain.png", "notes.txt"]
    );
}

#[test]
fn tags_stars_labels_comments_filter() {
    let (_d, _f, db, _root) = setup();
    let beach = id_of(&db, "beach.jpg");
    let mountain = id_of(&db, "mountain.png");
    db.add_tag(&[beach, mountain], "旅行").unwrap();
    db.add_tag(&[beach], "#海").unwrap();
    db.set_star(&[beach], 4).unwrap();
    db.set_label(&[mountain], 4).unwrap();
    db.set_comment(&[mountain], "富士山の写真").unwrap();

    assert_eq!(
        names(&db, &Scope::All, "#旅行"),
        vec!["beach.jpg", "mountain.png"]
    );
    assert_eq!(names(&db, &Scope::All, "#旅行 -#海"), vec!["mountain.png"]);
    assert_eq!(names(&db, &Scope::All, "star:3"), vec!["beach.jpg"]);
    assert_eq!(names(&db, &Scope::All, "label:緑"), vec!["mountain.png"]);
    assert_eq!(names(&db, &Scope::All, "富士山"), vec!["mountain.png"]);
    assert_eq!(
        names(&db, &Scope::All, "ext:jpg,pdf"),
        vec!["beach.jpg", "report.pdf"]
    );
    assert_eq!(
        names(&db, &Scope::All, "is:untagged is:file"),
        vec!["notes.txt", "report.pdf"]
    );

    let tags = db.tag_counts().unwrap();
    assert_eq!(tags, vec![("旅行".to_string(), 2), ("海".to_string(), 1)]);

    // rename into an existing tag merges
    db.rename_tag("海", "旅行").unwrap();
    assert_eq!(db.tag_counts().unwrap(), vec![("旅行".to_string(), 2)]);
}

#[test]
fn like_wildcards_are_literal() {
    let (_d, _f, db, _root) = setup();
    assert!(names(&db, &Scope::All, "%").is_empty());
    assert!(names(&db, &Scope::All, "_").is_empty());
}

#[test]
fn virtual_folders_manual_and_smart() {
    let (_d, _f, db, _root) = setup();
    let pdf = id_of(&db, "report.pdf");
    let notes = id_of(&db, "notes.txt");
    let p = db.create_profile("仕事", None).unwrap();
    db.add_to_profile(p, &[pdf, notes]).unwrap();
    assert_eq!(
        names(&db, &Scope::Profile(p), ""),
        vec!["notes.txt", "report.pdf"]
    );
    assert_eq!(
        names(&db, &Scope::Profile(p), "ext:pdf"),
        vec!["report.pdf"]
    );
    db.remove_from_profile(p, &[notes]).unwrap();
    assert_eq!(db.profile_count(p).unwrap(), 1);
    assert_eq!(db.profiles_of(pdf).unwrap(), vec![p]);

    db.set_star(&[notes], 5).unwrap();
    let smart = db.create_profile("お気に入り", Some("star:5")).unwrap();
    assert_eq!(names(&db, &Scope::Profile(smart), ""), vec!["notes.txt"]);
}

#[test]
fn rescan_keeps_metadata_of_deleted_files_as_missing() {
    let (_d, files, db, root) = setup();
    let pdf = id_of(&db, "report.pdf");
    db.add_tag(&[pdf], "大事").unwrap();
    fs::remove_file(files.path().join("report.pdf")).unwrap();
    fs::remove_file(files.path().join("photos/notes.txt")).unwrap();
    fs::write(files.path().join("new.md"), b"n").unwrap();
    let (_count, removed) = scan_root(&db.path, &root, None).unwrap();
    assert_eq!(removed, 1); // notes.txt had no metadata
    assert_eq!(names(&db, &Scope::All, "is:missing"), vec!["report.pdf"]);
    assert!(names(&db, &Scope::All, "").contains(&"new.md".to_string()));
    // coming back clears the flag
    fs::write(files.path().join("report.pdf"), b"pdf").unwrap();
    scan_root(&db.path, &root, None).unwrap();
    assert!(names(&db, &Scope::All, "is:missing").is_empty());
    assert_eq!(names(&db, &Scope::All, "#大事"), vec!["report.pdf"]);
}

#[test]
fn rename_folder_moves_children_and_keeps_tags() {
    let (_d, files, db, root) = setup();
    let beach = id_of(&db, "beach.jpg");
    db.add_tag(&[beach], "夏").unwrap();
    let dir = id_of(&db, "2024");
    db.rename(dir, "2025").unwrap();
    assert!(files.path().join("photos/2025/beach.jpg").exists());
    let f = db.file(beach).unwrap().unwrap();
    assert_eq!(
        f.path,
        path_key(&files.path().join("photos").join("2025").join("beach.jpg"))
    );
    assert_eq!(f.tags, vec!["夏"]);
    // a rescan must not duplicate or lose anything
    scan_root(&db.path, &root, None).unwrap();
    assert_eq!(names(&db, &Scope::All, "#夏"), vec!["beach.jpg"]);
    let in_2025 = Scope::Folder {
        path: path_key(&files.path().join("photos").join("2025")),
        recursive: false,
    };
    assert_eq!(names(&db, &in_2025, ""), vec!["beach.jpg", "mountain.png"]);
}

#[test]
fn drag_and_drop_registration_outside_roots() {
    let (_d, _f, db, _root) = setup();
    let other = tempfile::tempdir().unwrap();
    let p = other.path().join("dropped.zip");
    fs::write(&p, b"z").unwrap();
    let id = db.register_path(&p).unwrap();
    let again = db.register_path(&p).unwrap();
    assert_eq!(id, again);
    let pid = db.create_profile("集め", None).unwrap();
    db.add_to_profile(pid, &[id]).unwrap();
    assert_eq!(names(&db, &Scope::Profile(pid), ""), vec!["dropped.zip"]);
}

#[test]
fn removing_a_folder_clears_its_files_but_keeps_annotated_ones() {
    let (_d, files, db, root) = setup();
    let pdf = id_of(&db, "report.pdf");
    db.set_star(&[pdf], 2).unwrap();
    // a second registered folder nested inside the first must survive
    let photos = files.path().join("photos");
    db.add_root(&photos).unwrap();

    let (removed, kept) = db.remove_root(&root).unwrap();
    assert_eq!(kept, 1);
    assert_eq!(removed, 0); // only report.pdf was outside photos/, and it has a star
    assert_eq!(db.roots().unwrap(), vec![path_key(&photos)]);
    assert_eq!(
        names(&db, &Scope::All, ""),
        vec![
            "2024",
            "beach.jpg",
            "mountain.png",
            "notes.txt",
            "photos",
            "report.pdf"
        ]
    );

    let (removed, kept) = db.remove_root(&path_key(&photos)).unwrap();
    assert_eq!((removed, kept), (5, 0));
    assert_eq!(names(&db, &Scope::All, ""), vec!["report.pdf"]);
    assert!(files.path().join("photos").join("notes.txt").exists()); // disk untouched
}

#[test]
fn file_operations_leave_files_in_place_when_the_database_writer_is_busy() {
    let (_d, folder, db, _root) = setup();
    let id = id_of(&db, "report.pdf");
    let other = crate::db::open_conn(&db.path).unwrap();
    let _writer =
        rusqlite::Transaction::new_unchecked(&other, rusqlite::TransactionBehavior::Immediate)
            .unwrap();
    db.conn.busy_timeout(std::time::Duration::ZERO).unwrap();

    assert!(db.rename(id, "report-renamed.pdf").is_err());
    assert!(folder.path().join("report.pdf").is_file());
    assert!(!folder.path().join("report-renamed.pdf").exists());
    assert!(db.trash(&[id]).is_err());
    assert!(folder.path().join("report.pdf").is_file());
    assert_eq!(db.file(id).unwrap().unwrap().name, "report.pdf");
}

#[test]
fn searcher_answers_the_newest_file_and_sidebar_requests() {
    use crate::search::{Request, Searcher};
    let (_d, _files, db, _root) = setup();
    db.add_tag(&[id_of(&db, "report.pdf")], "launch").unwrap();
    let s = Searcher::new(db.path.clone(), || {});
    for (g, q) in [(1, "beach"), (2, "mountain"), (3, "ext:pdf")] {
        s.send(Request {
            generation: g,
            scope: Scope::All,
            filter: Filter::parse(q),
            sort: SortKey::Name,
            desc: false,
            limit: 100,
        });
        s.send_sidebar(g);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut files = None;
    let mut sidebar = None;
    while files.is_none() || sidebar.is_none() {
        if let Some(r) = s.latest().filter(|r| r.generation == 3) {
            files = Some(r);
        }
        if let Some(r) = s.latest_sidebar().filter(|r| r.generation == 3) {
            sidebar = Some(r);
        }
        if files.is_some() && sidebar.is_some() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no answer");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let names: Vec<String> = files
        .unwrap()
        .rows
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(names, vec!["report.pdf"]);
    assert_eq!(sidebar.unwrap().tag_counts.get("launch"), Some(&1));
}

#[test]
fn rescan_writes_only_what_changed() {
    let (_d, files, db, root) = setup();
    db.conn
        .execute_batch(
            "CREATE TABLE writes(n INTEGER); INSERT INTO writes VALUES (0);
             CREATE TRIGGER w1 AFTER UPDATE ON files BEGIN UPDATE writes SET n = n + 1; END;
             CREATE TRIGGER w2 AFTER INSERT ON files BEGIN UPDATE writes SET n = n + 1; END;",
        )
        .unwrap();
    let writes = || -> i64 {
        db.conn
            .query_row("SELECT n FROM writes", [], |r| r.get(0))
            .unwrap()
    };
    let (count, removed) = scan_root(&db.path, &root, None).unwrap();
    assert_eq!((count, removed), (6, 0)); // 2 folders + 4 files, .hidden skipped
    assert_eq!(writes(), 0);
    fs::write(files.path().join("report.pdf"), b"longer pdf").unwrap();
    scan_root(&db.path, &root, None).unwrap();
    assert_eq!(writes(), 1);
}

#[test]
fn rescan_handles_a_deleted_folder() {
    let (_d, files, db, root) = setup();
    let beach = id_of(&db, "beach.jpg");
    db.set_star(&[beach], 4).unwrap();
    fs::remove_dir_all(files.path().join("photos/2024")).unwrap();
    let (_count, removed) = scan_root(&db.path, &root, None).unwrap();
    assert_eq!(removed, 2); // the 2024 folder and mountain.png
    assert_eq!(names(&db, &Scope::All, "is:missing"), vec!["beach.jpg"]);
    assert_eq!(
        names(&db, &Scope::All, ""),
        vec!["beach.jpg", "notes.txt", "photos", "report.pdf"]
    );
}

#[test]
fn unreadable_root_leaves_the_index_alone() {
    let (_d, files, db, root) = setup();
    let before = names(&db, &Scope::All, "");
    let moved = files.path().with_extension("moved");
    fs::rename(files.path(), &moved).unwrap();
    assert!(scan_root(&db.path, &root, None).is_err());
    assert_eq!(names(&db, &Scope::All, ""), before);
    assert!(names(&db, &Scope::All, "is:missing").is_empty());
    fs::rename(&moved, files.path()).unwrap();
}

/// The way Mac apps spell a name on disk: が as か followed by a combining ゛.
fn on_disk(name: &str) -> String {
    let s: String = name.nfd().collect();
    assert_ne!(s, name);
    s
}

#[test]
fn compose_joins_split_characters_and_nothing_else() {
    for name in ["がんばるプラン.txt", "ヴ", "Café.pdf", "Việt", "한글"] {
        assert_eq!(compose(&on_disk(name)), name);
        assert_eq!(compose(name), name);
    }
    // characters of their own, which full normalisation would replace
    for name in [
        "塚\u{FA10}福\u{FA1B}.txt",
        "10\u{2126}",
        "か゛",
        "plain.txt",
        "",
    ] {
        assert_eq!(compose(name), name);
    }
}

#[test]
fn names_split_by_the_mac_are_found_and_sorted_like_typed_ones() {
    let (_d, files, db, root) = setup();
    let folder = files.path().join(on_disk("プロジェクト"));
    fs::create_dir(&folder).unwrap();
    for name in [
        &on_disk("がんばる.txt"),
        "がんばる2.txt",
        "か行.txt",
        "きれい.txt",
    ] {
        fs::write(folder.join(name), b"x").unwrap();
    }
    scan_root(&db.path, &root, None).unwrap();

    let found = vec!["がんばる.txt", "がんばる2.txt"];
    assert_eq!(names(&db, &Scope::All, "がんばる"), found);
    assert_eq!(names(&db, &Scope::All, &on_disk("がんばる")), found); // pasted
    assert_eq!(
        names(&db, &Scope::All, "プロジェクト"),
        vec!["プロジェクト"]
    );
    assert!(!names(&db, &Scope::All, "-が").contains(&"がんばる.txt".to_string()));
    let listed: Vec<String> = db
        .search(
            &Scope::Folder {
                path: path_key(&folder),
                recursive: false,
            },
            &Filter::default(),
            SortKey::Name,
            false,
            10,
        )
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(
        listed,
        vec!["か行.txt", "がんばる.txt", "がんばる2.txt", "きれい.txt"]
    );

    // the path keeps the spelling of the disk, so rescans recognise the file
    let id = id_of(&db, "がんばる.txt");
    db.add_tag(&[id], "大事").unwrap();
    let before = db.file(id).unwrap().unwrap();
    assert_eq!(before.path, path_key(&folder.join(on_disk("がんばる.txt"))));
    assert_eq!(scan_root(&db.path, &root, None).unwrap().1, 0);
    assert_eq!(db.file(id).unwrap().unwrap(), before);

    // keeping the name is no change, not a clash with the file itself
    db.rename(id, "がんばる.txt").unwrap();
    let renamed = db.rename(id, "がんばった.txt").unwrap();
    assert!(Path::new(&renamed).exists());
    assert_eq!(names(&db, &Scope::All, "#大事"), vec!["がんばった.txt"]);

    // and a deleted folder takes its files along
    fs::remove_dir_all(&folder).unwrap();
    scan_root(&db.path, &root, None).unwrap();
    assert_eq!(
        names(&db, &Scope::All, "is:missing"),
        vec!["がんばった.txt"]
    );
    assert_eq!(names(&db, &Scope::All, "きれい"), Vec::<String>::new());
}

#[test]
fn names_indexed_by_older_versions_are_composed_once() {
    let (data, _files, db, _root) = setup();
    let id = id_of(&db, "report.pdf");
    let as_before = |db: &Db| {
        db.conn
            .execute(
                "UPDATE files SET name = ? WHERE id = ?",
                rusqlite::params![on_disk("ガイド.pdf"), id],
            )
            .unwrap();
    };
    as_before(&db);
    db.conn.pragma_update(None, "user_version", 0).unwrap();
    assert!(names(&db, &Scope::All, "ガイド").is_empty());
    drop(db);
    let db = Db::open_in(data.path()).unwrap();
    assert_eq!(names(&db, &Scope::All, "ガイド"), vec!["ガイド.pdf"]);
    // already done: opening again does not go through every name
    as_before(&db);
    drop(db);
    let db = Db::open_in(data.path()).unwrap();
    assert!(names(&db, &Scope::All, "ガイド").is_empty());
}
