use std::env;
use std::fs;
use std::io::{BufRead, BufReader};

use crate::cursor::CursorPosition;
use crate::editor_rules;

use super::*;

/// A unique temp file name for a test, removed on drop.
struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        let mut tmp_file = env::temp_dir();
        tmp_file.push(format!("sl_liner_{}_{}.txt", name, std::process::id()));
        let _ = fs::remove_file(&tmp_file);
        TempFile(tmp_file)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn assert_cursor_pos(s: &str, cursor: usize, expected_pos: CursorPosition) {
    let buf = Buffer::from(s.to_owned());
    let words = editor_rules::divide_words_by_space(&buf);
    let pos = CursorPosition::get(cursor, &words[..]);
    assert!(
        expected_pos == pos,
        "buffer: {:?}, cursor: {}, expected pos: {:?}, pos: {:?}",
        s,
        cursor,
        expected_pos,
        pos
    );
}

#[test]
fn test_get_cursor_position() {
    use crate::cursor::CursorPosition::*;

    let tests = &[
        ("hi", 0, OnWordLeftEdge(0)),
        ("hi", 1, InWord(0)),
        ("hi", 2, OnWordRightEdge(0)),
        ("abc  abc", 4, InSpace(Some(0), Some(1))),
        ("abc  abc", 5, OnWordLeftEdge(1)),
        ("abc  abc", 6, InWord(1)),
        ("abc  abc", 8, OnWordRightEdge(1)),
        (" a", 0, InSpace(None, Some(0))),
        ("a ", 2, InSpace(Some(0), None)),
        ("", 0, InSpace(None, None)),
    ];

    for t in tests {
        assert_cursor_pos(t.0, t.1, t.2);
    }
}

fn assert_buffer_actions(start: &str, expected: &str, actions: &[Action]) {
    let mut buf = Buffer::from(start.to_owned());
    for a in actions {
        a.do_on(&mut buf);
    }

    assert_eq!(expected, String::from(buf));
}

#[test]
fn test_buffer_actions() {
    assert_buffer_actions(
        "",
        "h",
        &[
            Action::Insert {
                start: 0,
                text: "hi".to_owned(),
            },
            Action::Remove {
                start: 1,
                text: ".".to_owned(),
            },
        ],
    );
}

#[test]
fn test_history_indexing() {
    let mut h = History::new();
    h.push(Buffer::from("a")).unwrap();
    h.push(Buffer::from("b")).unwrap();
    h.push(Buffer::from("c")).unwrap();
    assert_eq!(h.len(), 3);
    assert_eq!(&h[0], "a");
    assert_eq!(&h[1], "b");
    assert_eq!(&h[2], "c");
}

#[test]
fn test_in_memory_history_truncating() {
    let mut h = History::new();
    h.set_max_history_size(2);
    for _ in 0..4 {
        h.push(Buffer::from("a")).unwrap();
        h.push(Buffer::from("b")).unwrap();
    }
    assert_eq!(h.len(), 2);
}

#[test]
fn test_in_file_history_truncating() {
    let tmp = TempFile::new("truncating");
    let tmp_file = &tmp.0;

    {
        let mut h = History::new();
        let _ = h.set_file_name_and_load_history(tmp_file).unwrap();
        h.set_max_history_size(5);
        for bytes in b'a'..=b'z' {
            h.push(Buffer::from(format!("{}", bytes as char))).unwrap();
        }
        let r = h.commit_to_file();
        assert!(r.is_ok());
    }

    let f = fs::File::open(tmp_file).unwrap();
    let r = BufReader::new(f);
    let count = r.lines().count();
    assert_eq!(count, 5);
}

static TEXT: &str = "a
b
c
d
";

#[test]
fn test_reading_from_file() {
    let tmp = TempFile::new("reading");
    let tmp_file = tmp.0.clone();
    fs::write(&tmp_file, TEXT).unwrap();
    let mut h = History::new();
    h.set_file_name_and_load_history(tmp_file).unwrap();
    assert_eq!(&h[0], "a");
    assert_eq!(&h[1], "b");
    assert_eq!(&h[2], "c");
    assert_eq!(&h[3], "d");
}

#[test]
fn test_shared_history() {
    let tmp = TempFile::new("shared");
    let tmp_file = tmp.0.clone();
    {
        let mut _f = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .create(true)
            .open(tmp_file.clone())
            .unwrap();
    }
    let mut h1 = History::new();
    assert_eq!(h1.len(), 0);
    h1.set_file_name_and_load_history(tmp_file.clone()).unwrap();
    assert_eq!(h1.len(), 0);
    let mut h2 = History::new();
    h2.set_file_name_and_load_history(tmp_file).unwrap();
    h1.set_search_context(Some("/a".to_string()));
    h1.push(Buffer::from("a")).unwrap();
    h1.push(Buffer::from("b")).unwrap();
    h2.push(Buffer::from("c")).unwrap();
    h2.push(Buffer::from("d")).unwrap();
    /*assert_eq!(h1.len(), 2);
    assert_eq!(h2.len(), 2);
    assert_eq!(h1.load_history(false).is_ok(), true);
    assert_eq!(h2.load_history(false).is_ok(), true);*/
    assert!(h1.load_history(false).is_ok());
    assert_eq!(h1.len(), 4);
    assert_eq!(h2.len(), 4);
    assert_eq!(&h1[0], "c");
    assert_eq!(&h1[1], "d");
    assert_eq!(&h1[2], "a");
    assert_eq!(&h1[3], "b");
    assert_eq!(&h2[0], "a");
    assert_eq!(&h2[1], "b");
    assert_eq!(&h2[2], "c");
    assert_eq!(&h2[3], "d");

    h1.set_search_context(Some("/a/b".to_string()));
    h1.push(Buffer::from("a")).unwrap();
    assert_eq!(&h1[0], "c");
    assert_eq!(&h1[1], "d");
    assert_eq!(&h1[2], "b");
    assert_eq!(&h1[3], "a");
    assert!(h2.load_history(false).is_ok());
    assert_eq!(h2.len(), 4);
    assert_eq!(&h2[0], "b");
    assert_eq!(&h2[1], "a");
    assert_eq!(&h2[2], "c");
    assert_eq!(&h2[3], "d");
    h1.set_search_context(Some("/a/b/1".to_string()));
    h1.push(Buffer::from("a")).unwrap();
    h1.set_search_context(Some("/a/b/2".to_string()));
    h1.push(Buffer::from("a")).unwrap();
    h1.set_search_context(Some("/a/b/3".to_string()));
    h1.push(Buffer::from("a")).unwrap();
    assert!(h2.load_history(false).is_ok());
    assert_eq!(&h2[1], "a");
    assert_eq!(h1.get_context(3).as_ref().unwrap().len(), 5);
    assert!(
        h1.get_context(3)
            .as_ref()
            .unwrap()
            .contains(&"/a".to_string())
    );
    assert!(
        h1.get_context(3)
            .as_ref()
            .unwrap()
            .contains(&"/a/b".to_string())
    );
    assert!(
        h1.get_context(3)
            .as_ref()
            .unwrap()
            .contains(&"/a/b/1".to_string())
    );
    assert!(
        h1.get_context(3)
            .as_ref()
            .unwrap()
            .contains(&"/a/b/2".to_string())
    );
    assert!(
        h1.get_context(3)
            .as_ref()
            .unwrap()
            .contains(&"/a/b/3".to_string())
    );
    assert_eq!(h2.get_context(1).as_ref().unwrap().len(), 5);
    assert!(
        h2.get_context(1)
            .as_ref()
            .unwrap()
            .contains(&"/a".to_string())
    );
    assert!(
        h2.get_context(1)
            .as_ref()
            .unwrap()
            .contains(&"/a/b".to_string())
    );
    assert!(
        h2.get_context(1)
            .as_ref()
            .unwrap()
            .contains(&"/a/b/1".to_string())
    );
    assert!(
        h2.get_context(1)
            .as_ref()
            .unwrap()
            .contains(&"/a/b/2".to_string())
    );
    assert!(
        h2.get_context(1)
            .as_ref()
            .unwrap()
            .contains(&"/a/b/3".to_string())
    );
    h1.set_search_context(Some("/a/b/4".to_string()));
    h1.push(Buffer::from("a")).unwrap();
    h1.set_search_context(Some("/a/b/1".to_string()));
    h1.push(Buffer::from("a")).unwrap();
    assert!(h2.load_history(false).is_ok());
    assert_eq!(h1.get_context(3).as_ref().unwrap().len(), 1);
    assert_eq!(h1.get_context(3).as_ref().unwrap().first().unwrap(), "*");
    assert_eq!(h2.get_context(1).as_ref().unwrap().len(), 1);
    assert_eq!(h2.get_context(1).as_ref().unwrap().first().unwrap(), "*");
}

#[test]
fn test_multiline_history_file() {
    // Issue #24, multiline entries were split into one entry per line when the
    // history was loaded from the file.
    let tmp = TempFile::new("multiline");
    let entries = [
        "single",
        "first line\\\nsecond line",
        "(defn f ()\n  (+ 1 2))",
        "#starts with a hash",
        "trailing newline\n",
        "carriage\rreturn",
        "\n",
        "last",
    ];
    {
        let mut h = History::new();
        h.set_file_name_and_load_history(&tmp.0).unwrap();
        h.set_search_context(Some("ctx".to_string()));
        for e in entries {
            h.push(e).unwrap();
        }
        assert_eq!(h.len(), entries.len());
    }
    // Pushes append to the file.
    let mut h = History::new();
    h.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(h.len(), entries.len());
    for (i, e) in entries.iter().enumerate() {
        assert_eq!(&h[i], *e);
        assert_eq!(h.get_context(i), &Some(vec!["ctx".to_string()]));
    }
    // Commit rewrites the whole file.
    h.commit_to_file().unwrap();
    let mut h2 = History::new();
    h2.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(h2.len(), entries.len());
    for (i, e) in entries.iter().enumerate() {
        assert_eq!(&h2[i], *e);
    }
    // The file size is current after the commit (no reload needed), and a
    // reload still has the entries.
    assert!(h.load_history(false).is_ok());
    assert_eq!(h.len(), entries.len());
    assert_eq!(&h[1], entries[1]);
}

#[test]
fn test_history_file_format() {
    let tmp = TempFile::new("format");
    let mut h = History::new();
    h.set_file_name_and_load_history(&tmp.0).unwrap();
    h.push("one").unwrap();
    h.push("two\nlines").unwrap();
    h.push("#hash").unwrap();
    let text = fs::read_to_string(&tmp.0).unwrap();
    assert_eq!(text, "one\n#<ml>2\ntwo\nlines\n#<ml>1\n#hash\n");
}

#[test]
fn test_history_file_old_format_and_bad_input() {
    let tmp = TempFile::new("old_format");
    let mut bytes = Vec::new();
    // Comments are skipped, CRLF line endings are handled.
    bytes.extend_from_slice(b"# a comment\r\nfirst\r\n");
    // Invalid UTF-8 used to stop the load.
    bytes.extend_from_slice(b"bad \xFF utf8\n");
    bytes.extend_from_slice(b"#<ctx>/a:/b\nwith context\n");
    // Truncated multiline entry at the end of the file.
    bytes.extend_from_slice(b"after\n#<ml>3\nonly\n");
    fs::write(&tmp.0, &bytes).unwrap();
    let mut h = History::new();
    h.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(h.len(), 5);
    assert_eq!(&h[0], "first");
    assert_eq!(&h[1], "bad \u{FFFD} utf8");
    assert_eq!(&h[2], "with context");
    assert_eq!(
        h.get_context(2),
        &Some(vec!["/a".to_string(), "/b".to_string()])
    );
    assert_eq!(h.get_context(3), &None);
    assert_eq!(&h[3], "after");
    assert_eq!(&h[4], "only");
}

#[test]
fn test_history_huge_multiline_count() {
    // A corrupt (or foreign) count used to be a capacity: "capacity
    // overflow" on every start.
    let tmp = TempFile::new("huge_ml");
    fs::write(&tmp.0, "first\n#<ml>18446744073709551615\na\nb\n").unwrap();
    let mut h = History::new();
    h.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(&h[0], "first");
    assert_eq!(&h[1], "a\nb");
}

#[test]
fn test_history_throwaway() {
    let tmp = TempFile::new("throwaway");
    let mut h = History::new();
    h.set_file_name_and_load_history(&tmp.0).unwrap();
    h.push("keep").unwrap();
    h.push_throwaway("oops").unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(&h[1], "oops");
    // Throwaway items are not written to the file.
    h.commit_to_file().unwrap();
    let mut h2 = History::new();
    h2.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(h2.len(), 1);
    // And are removed by the next push.
    h.push("next").unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(&h[0], "keep");
    assert_eq!(&h[1], "next");
}

#[test]
fn test_history_dedup_and_search() {
    let mut h = History::new();
    for item in ["ls", "cd /tmp", "ls -l", "ls", "echo ls"] {
        h.push(item).unwrap();
    }
    // The older "ls" was removed.
    assert_eq!(h.len(), 4);
    assert_eq!(&h[3], "echo ls");
    assert_eq!(h.get_newest_match(None, "ls"), Some(2));
    assert_eq!(h.get_newest_match(Some(2), "ls"), Some(1));
    assert_eq!(h.get_newest_match(Some(0), "ls"), None);
    assert_eq!(h.search_index("ls"), vec![1, 2, 3]);
    assert!(h.search_index("nothing").is_empty());
    // Entries that contain the term first, then the ones that start with it.
    assert_eq!(h.get_history_subset("ls"), vec![3, 1, 2]);
    // Push the same as the last item does nothing.
    h.push("echo ls").unwrap();
    assert_eq!(h.len(), 4);
    h.clear_history();
    assert!(h.is_empty());
    assert!(h.commit_to_file().is_err());
    assert!(h.load_history(false).is_err());
}

#[test]
fn test_history_throwaway_reload() {
    // A throwaway survives a reload of shared history and the real entries
    // are all committed (a stale throwaway count dropped the newest one).
    let tmp = TempFile::new("throwaway_reload");
    let mut a = History::new();
    a.set_file_name_and_load_history(&tmp.0).unwrap();
    let mut b = History::new();
    b.set_file_name_and_load_history(&tmp.0).unwrap();
    b.push("one").unwrap();
    b.push("two").unwrap();
    a.push_throwaway("bad").unwrap();
    a.load_history(false).unwrap();
    assert_eq!(a.len(), 3);
    assert_eq!(&a[1], "two");
    assert_eq!(&a[2], "bad");
    a.commit_to_file().unwrap();
    let mut c = History::new();
    c.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!(&c[1], "two");
    // The next push still removes the throwaway.
    a.push("three").unwrap();
    assert_eq!(a.len(), 3);
    assert_eq!(&a[2], "three");
    // Clearing resets it.
    a.push_throwaway("bad").unwrap();
    a.clear_history();
    a.push("x").unwrap();
    assert_eq!(a.len(), 1);
}

#[test]
fn test_history_crlf_context() {
    let tmp = TempFile::new("crlf_ctx");
    fs::write(&tmp.0, "#<ctx>a:b\r\none\r\n").unwrap();
    let mut h = History::new();
    h.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(&h[0], "one");
    assert_eq!(
        h.get_context(0),
        &Some(vec!["a".to_string(), "b".to_string()])
    );
}

#[test]
fn test_history_context_search() {
    let mut h = History::new();
    h.set_search_context(Some("/a".to_string()));
    h.push("ls one").unwrap();
    h.set_search_context(Some("/b".to_string()));
    h.push("ls two").unwrap();
    h.push("cat ls").unwrap();
    // In /a the match from /a is found before the newer one from /b.
    h.set_search_context(Some("/a".to_string()));
    assert_eq!(h.get_newest_match(None, "ls"), Some(0));
    // In /b (or with no context) the newest.
    h.set_search_context(Some("/b".to_string()));
    assert_eq!(h.get_newest_match(None, "ls"), Some(1));
    h.set_search_context(None);
    assert_eq!(h.get_newest_match(None, "ls"), Some(1));
    // No match in the context: the newest that starts with it.
    h.set_search_context(Some("/c".to_string()));
    assert_eq!(h.get_newest_match(None, "ls"), Some(1));
    // The subset: containing it, starting with it, then starting with it in
    // the context (nearest last).
    h.set_search_context(Some("/a".to_string()));
    assert_eq!(h.get_history_subset("ls"), vec![2, 1, 0]);
    h.set_search_context(Some("/b".to_string()));
    assert_eq!(h.get_history_subset("ls"), vec![2, 0, 1]);
}

#[test]
fn test_history_context_merge() {
    let mut h = History::new();
    h.set_max_contexts(2);
    h.set_search_context(Some("/a".to_string()));
    h.push("make").unwrap();
    // The same item in another context is moved to the end with both.
    h.set_search_context(Some("/b".to_string()));
    h.push("make").unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(
        h.get_context(0),
        &Some(vec!["/a".to_string(), "/b".to_string()])
    );
    // Same item, a context it has: nothing changes.
    h.push("make").unwrap();
    assert_eq!(h.len(), 1);
    // More than max contexts: any context (*), it matches everywhere.
    h.set_search_context(Some("/c".to_string()));
    h.push("make").unwrap();
    assert_eq!(h.get_context(0), &Some(vec!["*".to_string()]));
    h.push("other").unwrap();
    h.set_search_context(Some("/z".to_string()));
    assert_eq!(h.get_newest_match(None, "make"), Some(0));
    // A * search context makes it *.
    h.set_search_context(Some("*".to_string()));
    h.push("other").unwrap();
    assert_eq!(h.get_context(1), &Some(vec!["*".to_string()]));
}

#[test]
fn test_history_file_not_found() {
    let tmp = TempFile::new("not_found");
    let mut h = History::new();
    assert!(h.file_name().is_none());
    // A file that does not exist is created (empty history).
    assert_eq!(h.set_file_name_and_load_history(&tmp.0).unwrap(), 0);
    assert!(tmp.0.exists());
    assert_eq!(h.file_name(), tmp.0.to_str());
    assert!(h.is_empty());
    h.push("one").unwrap();
    assert_eq!(fs::read_to_string(&tmp.0).unwrap(), "one\n");
    // Loading a file that is not there is an error, the history is kept.
    let missing = TempFile::new("missing");
    assert!(h.load_history_file(&missing.0, false).is_err());
    assert_eq!(h.len(), 1);
    // The file removed: load_history fails, push still works (in memory).
    fs::remove_file(&tmp.0).unwrap();
    assert!(h.load_history(false).is_err());
    h.push("two").unwrap();
    assert_eq!(h.len(), 2);
}

#[cfg(unix)]
#[test]
fn test_history_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    // A new history file is created private.
    let tmp = TempFile::new("mode_new");
    let mut h = History::new();
    h.set_file_name_and_load_history(&tmp.0).unwrap();
    assert_eq!(mode(&tmp.0), 0o600);
    // So is a new file written by a commit.
    let other = TempFile::new("mode_commit");
    h.push("secret").unwrap();
    h.commit_to_file_path(&other.0).unwrap();
    assert_eq!(mode(&other.0), 0o600);
    // An existing file keeps its mode.
    fs::set_permissions(&other.0, fs::Permissions::from_mode(0o640)).unwrap();
    h.commit_to_file_path(&other.0).unwrap();
    assert_eq!(mode(&other.0), 0o640);
}
