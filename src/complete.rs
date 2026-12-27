use super::event::Event;
use std::path::PathBuf;

/// A coarse class of candidate, for a marker glyph/color and grouping. Covers
/// bash `complete -A` actions and common zsh tags; [`Kind::Other`] is the
/// catch-all so a new source needs no reshape of this enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An executable found on `PATH`.
    Command,
    /// A shell builtin.
    Builtin,
    /// An alias.
    Alias,
    /// A shell function.
    Function,
    /// A reserved word.
    Keyword,
    /// A shell variable (`$VAR`).
    Variable,
    /// A file.
    File,
    /// A directory.
    Dir,
    /// A symbolic link.
    Symlink,
    /// A command option (`--foo`, `-x`).
    Option,
    /// A host name.
    Hostname,
    /// A user.
    User,
    /// A group.
    Group,
    /// A signal (for `kill` and the like).
    Signal,
    /// Anything else: a zsh tag, a host-defined class, a rare bash action.
    Other(String),
}

/// One completion candidate: the text inserted into the line, plus optional
/// presentation metadata (description, kind, group, icon).
///
/// `text` replaces the word being completed. The other fields are shown
/// alongside it (a description column, a kind marker) and are ignored by a
/// completer that has nothing to add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Text inserted into the line (replaces the word being completed).
    pub text: String,
    /// Optional description shown alongside `text`.
    pub desc: Option<String>,
    /// Optional class, for a marker glyph/color and grouping.
    pub kind: Option<Kind>,
    /// Optional grouping heading (rendered as a section label / sort key).
    pub group: Option<String>,
    /// Optional icon glyph. Rendered only if enabled; must be width-aware.
    pub icon: Option<String>,
}

impl Candidate {
    /// A candidate with only `text`.
    pub fn new(text: impl Into<String>) -> Self {
        Candidate {
            text: text.into(),
            desc: None,
            kind: None,
            group: None,
            icon: None,
        }
    }

    /// A candidate with a description shown alongside `text`.
    pub fn described(text: impl Into<String>, desc: impl Into<String>) -> Self {
        Candidate {
            desc: Some(desc.into()),
            ..Candidate::new(text)
        }
    }
}

impl From<String> for Candidate {
    fn from(text: String) -> Self {
        Candidate::new(text)
    }
}

impl From<&str> for Candidate {
    fn from(text: &str) -> Self {
        Candidate::new(text)
    }
}

/// How a completion menu is shown and driven.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuStyle {
    /// An inline list below the prompt with a movable highlight (the default).
    /// Tab / Down / Ctrl-N move the highlight forward, Shift-Tab / Up / Ctrl-P
    /// backward, Enter accepts the highlighted candidate (inserting it without
    /// running the line), Esc / Ctrl-G closes without inserting.
    #[default]
    InlineList,
    /// Cycle the candidate in place: each Tab replaces the word with the next
    /// candidate (wrapping).
    MenuComplete,
}

/// Provides completions for the word before the cursor (Tab).
pub trait Completer {
    /// The candidates for `start` (each [`Candidate::text`] replaces `start`).
    fn completions(&mut self, start: &str) -> Vec<Candidate>;
    /// Called for editor events (see [`EventKind`](crate::EventKind)).
    fn on_event(&mut self, _event: Event) {}
}

/// Completer with no completions
#[derive(Default)]
pub struct EmptyCompleter;

impl EmptyCompleter {
    pub fn new() -> EmptyCompleter {
        EmptyCompleter
    }
}

impl Completer for EmptyCompleter {
    fn completions(&mut self, _start: &str) -> Vec<Candidate> {
        Vec::new()
    }
}

/// Completer that can be seeded with a list of prefixes..
pub struct BasicCompleter {
    prefixes: Vec<String>,
}

impl BasicCompleter {
    pub fn new<T: Into<String>>(prefixes: Vec<T>) -> BasicCompleter {
        BasicCompleter {
            prefixes: prefixes.into_iter().map(|s| s.into()).collect(),
        }
    }
}

impl Completer for BasicCompleter {
    fn completions(&mut self, start: &str) -> Vec<Candidate> {
        self.prefixes
            .iter()
            .filter(|s| s.starts_with(start))
            .map(|s| Candidate::new(s.clone()))
            .collect()
    }
}

/// Completer for filenames in the current working_dir
pub struct FilenameCompleter {
    working_dir: Option<PathBuf>,
    case_sensitive: bool,
}

impl FilenameCompleter {
    /// Complete file names relative to working_dir (the current directory if
    /// None).  Case sensitive except on Windows.
    pub fn new<T: Into<PathBuf>>(working_dir: Option<T>) -> Self {
        Self::with_case_sensitivity(working_dir, !cfg!(windows))
    }

    pub fn with_case_sensitivity<T: Into<PathBuf>>(
        working_dir: Option<T>,
        case_sensitive: bool,
    ) -> Self {
        FilenameCompleter {
            working_dir: working_dir.map(|p| p.into()),
            case_sensitive,
        }
    }

    /// The completions, windows selects Windows path conventions (a separate
    /// argument so they can be tested anywhere).
    fn complete(&self, start: &str, windows: bool) -> Vec<Candidate> {
        let is_sep = |c: char| c == '/' || (windows && c == '\\');
        let (quote, word) = match start.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let rest = &start[1..];
                (Some(q), rest.strip_suffix(q).unwrap_or(rest).to_string())
            }
            // A backslash is a path separator on Windows, not an escape.
            _ if windows => (None, start.to_string()),
            _ => (None, start.replace(r"\ ", " ")),
        };

        // Split into the directory (with the trailing separator) and the start
        // of the file name.
        let (mut dir_part, mut prefix) = match word.rfind(is_sep) {
            Some(i) => (word[..=i].to_string(), word[i + 1..].to_string()),
            // Drive relative (the current directory of drive C:), C:foo.
            None if windows && is_drive(&word) => (word[..2].to_string(), word[2..].to_string()),
            None => (String::new(), word.clone()),
        };
        // Directories end with the separator that was typed (on Windows).
        let sep = match dir_part.chars().rev().find(|c| is_sep(*c)) {
            Some(c) => c,
            None if windows => '\\',
            None => '/',
        };
        if prefix == ".." {
            // Complete the contents of the parent directory.
            dir_part.push_str("..");
            dir_part.push(sep);
            prefix.clear();
        }

        let search_dir = if dir_part.is_empty() {
            self.working_dir
                .clone()
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            let dir = PathBuf::from(&dir_part);
            match &self.working_dir {
                // Joining a drive relative path (C:) replaces the working dir
                // on Windows.
                Some(wd) if dir.is_relative() => wd.join(dir),
                _ => dir,
            }
        };

        let read_dir = match search_dir.read_dir() {
            Ok(x) => x,
            Err(_) => return vec![],
        };

        let prefix_cmp = if self.case_sensitive {
            prefix
        } else {
            prefix.to_lowercase()
        };
        let mut matches: Vec<Candidate> = vec![];
        for entry in read_dir.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let matched = if self.case_sensitive {
                file_name.starts_with(&prefix_cmp)
            } else {
                file_name.to_lowercase().starts_with(&prefix_cmp)
            };
            if !matched {
                continue;
            }
            let mut completion = format!("{}{}", dir_part, file_name);
            // Follows symlinks.
            if entry.path().is_dir() {
                completion.push(sep);
            }
            // The actual entry type (a symlink is a Symlink even when it points
            // at a directory).
            let kind = match entry.file_type() {
                Ok(ft) if ft.is_symlink() => Kind::Symlink,
                Ok(ft) if ft.is_dir() => Kind::Dir,
                _ => Kind::File,
            };
            matches.push(Candidate {
                kind: Some(kind),
                ..Candidate::new(match quote {
                    Some(q) => format!("{}{}", q, completion),
                    // No backslash escapes on Windows, quote instead.
                    None if windows && completion.contains(' ') => format!("\"{}", completion),
                    None => completion.replace(' ', r"\ "),
                })
            });
        }

        matches
    }
}

/// Starts with a drive letter and colon (C:).
fn is_drive(word: &str) -> bool {
    let b = word.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

impl Completer for FilenameCompleter {
    /// Complete the file name start (relative to the working dir if not
    /// absolute).  start can begin with a quote (' or "), then the completions
    /// start with the quote and spaces are not escaped.  Otherwise spaces are
    /// escaped with a backslash (on Windows the completion starts with a "
    /// instead, backslash is a path separator).  Directories end with a / (on
    /// Windows with the last separator typed, \ if none).
    fn completions(&mut self, start: &str) -> Vec<Candidate> {
        self.complete(start, cfg!(windows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Temp dir with some files, removed on drop.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let mut dir = std::env::temp_dir();
            dir.push(format!("sl_liner_{}_{}", name, std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("subdir")).unwrap();
            fs::create_dir_all(dir.join("Some Dir")).unwrap();
            for f in [
                "foo.txt",
                "foobar.rs",
                "Foo.md",
                ".hidden",
                "subdir/inner.txt",
            ] {
                fs::write(dir.join(f), b"").unwrap();
            }
            TestDir(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Completions with unix conventions (on any platform), as text.
    fn complete(completer: &mut FilenameCompleter, start: &str) -> Vec<String> {
        let mut res: Vec<String> = completer
            .complete(start, false)
            .into_iter()
            .map(|c| c.text)
            .collect();
        res.sort();
        res
    }

    /// Completions with Windows conventions (on any platform), as text.
    fn complete_win(completer: &mut FilenameCompleter, start: &str) -> Vec<String> {
        let mut res: Vec<String> = completer
            .complete(start, true)
            .into_iter()
            .map(|c| c.text)
            .collect();
        res.sort();
        res
    }

    /// A completer's candidate texts, sorted (for trait-level assertions).
    fn texts(completer: &mut impl Completer, start: &str) -> Vec<String> {
        let mut res: Vec<String> = completer
            .completions(start)
            .into_iter()
            .map(|c| c.text)
            .collect();
        res.sort();
        res
    }

    /// Case sensitive completer (the default is not on Windows).
    fn case_sensitive(working_dir: Option<PathBuf>) -> FilenameCompleter {
        FilenameCompleter::with_case_sensitivity(working_dir, true)
    }

    #[test]
    fn test_filename_completer() {
        let dir = TestDir::new("complete");
        let mut c = case_sensitive(Some(dir.0.clone()));
        assert_eq!(complete(&mut c, "foo"), vec!["foo.txt", "foobar.rs"]);
        assert_eq!(complete(&mut c, "foob"), vec!["foobar.rs"]);
        assert_eq!(complete(&mut c, "sub"), vec!["subdir/"]);
        assert_eq!(complete(&mut c, "subdir/"), vec!["subdir/inner.txt"]);
        assert_eq!(complete(&mut c, "subdir/in"), vec!["subdir/inner.txt"]);
        assert_eq!(complete(&mut c, "."), vec![".hidden"]);
        assert_eq!(complete(&mut c, "nothing"), Vec::<String>::new());
        assert_eq!(complete(&mut c, "nodir/x"), Vec::<String>::new());
        assert_eq!(complete(&mut c, "").len(), 6);
        // Spaces are escaped (and unescaped in the input).
        assert_eq!(complete(&mut c, "So"), vec![r"Some\ Dir/"]);
        assert_eq!(complete(&mut c, r"Some\ "), vec![r"Some\ Dir/"]);
        // Parent dir.
        let name = dir.0.file_name().unwrap().to_string_lossy().into_owned();
        let mut sub = case_sensitive(Some(dir.0.join("subdir")));
        assert!(complete(&mut sub, "..").contains(&"../foo.txt".to_string()));
        assert!(complete(&mut sub, "../").contains(&"../subdir/".to_string()));
        assert!(
            complete(&mut sub, &format!("../../{}/fo", name))
                .contains(&format!("../../{}/foo.txt", name))
        );
    }

    #[test]
    fn test_filename_completer_absolute() {
        let dir = TestDir::new("complete_abs");
        let mut c = case_sensitive(None);
        let start = format!("{}/foo", dir.0.to_string_lossy());
        assert_eq!(
            complete(&mut c, &start),
            vec![format!("{}.txt", start), format!("{}bar.rs", start)]
        );
    }

    #[test]
    fn test_filename_completer_quoted() {
        let dir = TestDir::new("complete_quoted");
        let mut c = case_sensitive(Some(dir.0.clone()));
        // An open quote (the last char used to be dropped).
        assert_eq!(complete(&mut c, "\"foob"), vec!["\"foobar.rs"]);
        assert_eq!(complete(&mut c, "'Some D"), vec!["'Some Dir/"]);
        // Closed quote.
        assert_eq!(complete(&mut c, "\"foob\""), vec!["\"foobar.rs"]);
        assert_eq!(complete(&mut c, "\""), complete(&mut c, "\"\""));
    }

    #[test]
    fn test_filename_completer_case_insensitive() {
        let dir = TestDir::new("complete_case");
        let mut c = FilenameCompleter::with_case_sensitivity(Some(&dir.0), false);
        assert_eq!(
            complete(&mut c, "FOO"),
            vec!["Foo.md", "foo.txt", "foobar.rs"]
        );
        // Only the last part is matched ignoring case (the directory is used
        // as typed, it would only be found on a case insensitive filesystem).
        assert_eq!(complete(&mut c, "subdir/IN"), vec!["subdir/inner.txt"]);
        let mut c = case_sensitive(Some(dir.0.clone()));
        assert_eq!(complete(&mut c, "Foo"), vec!["Foo.md"]);
    }

    #[test]
    fn test_basic_and_empty_completer() {
        let mut c = BasicCompleter::new(vec!["apple", "apricot", "banana"]);
        assert_eq!(texts(&mut c, "ap"), vec!["apple", "apricot"]);
        assert!(texts(&mut c, "x").is_empty());
        let mut c = EmptyCompleter::new();
        assert!(c.completions("a").is_empty());
    }

    #[test]
    fn test_candidate_constructors() {
        let c = Candidate::new("foo");
        assert_eq!(c.text, "foo");
        assert!(c.desc.is_none() && c.kind.is_none() && c.group.is_none() && c.icon.is_none());

        let d = Candidate::described("foo", "a description");
        assert_eq!(d.text, "foo");
        assert_eq!(d.desc.as_deref(), Some("a description"));
        assert!(d.kind.is_none() && d.group.is_none() && d.icon.is_none());

        // From<String> and From<&str>.
        let f: Candidate = String::from("bar").into();
        assert_eq!(f.text, "bar");
        let g: Candidate = "baz".into();
        assert_eq!(g.text, "baz");

        // A built-in completer's candidates carry only their text for now.
        let mut b = BasicCompleter::new(vec!["apple", "apricot"]);
        let cs = b.completions("ap");
        assert_eq!(cs.len(), 2);
        assert!(cs.iter().all(|c| c.desc.is_none() && c.kind.is_none()));
    }

    #[test]
    fn test_filename_completer_kind() {
        let dir = TestDir::new("complete_kind");
        let mut c = case_sensitive(Some(dir.0.clone()));
        // A directory gets a trailing separator and Kind::Dir.
        let cs = c.completions("sub");
        assert_eq!(cs.len(), 1);
        assert_eq!(cs[0].text, "subdir/");
        assert_eq!(cs[0].kind, Some(Kind::Dir));
        // Files are Kind::File.
        let cs = c.completions("foo");
        assert!(!cs.is_empty());
        assert!(cs.iter().all(|x| x.kind == Some(Kind::File)), "{:?}", cs);
    }

    #[test]
    fn test_filename_completer_windows() {
        let dir = TestDir::new("complete_win");
        let mut c = case_sensitive(Some(dir.0.clone()));
        // Directories end with \ unless / was typed.
        assert_eq!(complete_win(&mut c, "sub"), vec!["subdir\\"]);
        assert_eq!(complete_win(&mut c, "subdir/"), vec!["subdir/inner.txt"]);
        // Spaces are not escaped (backslash is a separator), the completion
        // is quoted instead.
        assert_eq!(complete_win(&mut c, "So"), vec!["\"Some Dir\\"]);
        assert_eq!(complete_win(&mut c, "\"So"), vec!["\"Some Dir\\"]);
        // Drive relative path (C:foo is foo in the current dir of drive C:),
        // on unix C: is a dir name so this finds the files in dir/C:.
        if !cfg!(windows) {
            fs::create_dir_all(dir.0.join("C:")).unwrap();
            fs::write(dir.0.join("C:").join("file.txt"), b"").unwrap();
            assert_eq!(complete_win(&mut c, "C:fi"), vec!["C:file.txt"]);
            assert_eq!(complete(&mut c, "C:fi"), Vec::<String>::new());
        }
        // Case insensitive by default on Windows.
        let c = FilenameCompleter::new(Some(dir.0.clone()));
        assert_eq!(c.case_sensitive, !cfg!(windows));
    }

    #[cfg(windows)]
    #[test]
    fn test_filename_completer_windows_paths() {
        let dir = TestDir::new("complete_win_paths");
        let mut c = FilenameCompleter::new(Some(dir.0.clone()));
        assert_eq!(complete(&mut c, "subdir\\in"), Vec::<String>::new());
        assert_eq!(texts(&mut c, "subdir\\in"), vec!["subdir\\inner.txt"]);
        assert_eq!(texts(&mut c, "FOO."), vec!["Foo.md", "foo.txt"]);
        let mut sub = FilenameCompleter::new(Some(dir.0.join("subdir")));
        assert!(texts(&mut sub, "..").contains(&"..\\foo.txt".to_string()));
        // Absolute with a drive.
        let start = format!("{}\\subdir\\in", dir.0.to_string_lossy());
        assert_eq!(texts(&mut c, &start), vec![format!("{}ner.txt", start)]);
    }
}
