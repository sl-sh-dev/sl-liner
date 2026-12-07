use super::event::Event;
use std::path::PathBuf;

/// Provides completions for the word before the cursor (Tab).
pub trait Completer {
    /// The completions for start (each replaces start).
    fn completions(&mut self, start: &str) -> Vec<String>;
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
    fn completions(&mut self, _start: &str) -> Vec<String> {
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
    fn completions(&mut self, start: &str) -> Vec<String> {
        self.prefixes
            .iter()
            .filter(|s| s.starts_with(start))
            .cloned()
            .collect()
    }
}

/// Completer for filenames in the current working_dir
pub struct FilenameCompleter {
    working_dir: Option<PathBuf>,
    case_sensitive: bool,
}

impl FilenameCompleter {
    pub fn new<T: Into<PathBuf>>(working_dir: Option<T>) -> Self {
        FilenameCompleter {
            working_dir: working_dir.map(|p| p.into()),
            case_sensitive: true,
        }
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
}

/// True if c separates path components.
fn is_path_separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

impl Completer for FilenameCompleter {
    /// Complete the file name start (relative to the working dir if not
    /// absolute).  start can begin with a quote (' or "), then the completions
    /// start with the quote and spaces are not escaped.  Otherwise spaces are
    /// escaped with a backslash.  Directories end with a /.
    fn completions(&mut self, start: &str) -> Vec<String> {
        let (quote, word) = match start.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let rest = &start[1..];
                (Some(q), rest.strip_suffix(q).unwrap_or(rest).to_string())
            }
            _ => (None, start.replace(r"\ ", " ")),
        };

        // Split into the directory (with the trailing separator) and the start
        // of the file name.
        let (mut dir_part, mut prefix) = match word.rfind(is_path_separator) {
            Some(i) => (word[..=i].to_string(), word[i + 1..].to_string()),
            None => (String::new(), word.clone()),
        };
        if prefix == ".." {
            // Complete the contents of the parent directory.
            dir_part.push_str("../");
            prefix.clear();
        }

        let search_dir = if dir_part.is_empty() {
            self.working_dir
                .clone()
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            let dir = PathBuf::from(&dir_part);
            match &self.working_dir {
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
        let mut matches = vec![];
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
                completion.push('/');
            }
            matches.push(match quote {
                Some(q) => format!("{}{}", q, completion),
                None => completion.replace(' ', r"\ "),
            });
        }

        matches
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

    fn complete(completer: &mut FilenameCompleter, start: &str) -> Vec<String> {
        let mut res = completer.completions(start);
        res.sort();
        res
    }

    #[test]
    fn test_filename_completer() {
        let dir = TestDir::new("complete");
        let mut c = FilenameCompleter::new(Some(&dir.0));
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
        let mut sub = FilenameCompleter::new(Some(dir.0.join("subdir")));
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
        let mut c = FilenameCompleter::new(None::<PathBuf>);
        let start = format!("{}/foo", dir.0.to_string_lossy());
        assert_eq!(
            complete(&mut c, &start),
            vec![format!("{}.txt", start), format!("{}bar.rs", start)]
        );
    }

    #[test]
    fn test_filename_completer_quoted() {
        let dir = TestDir::new("complete_quoted");
        let mut c = FilenameCompleter::new(Some(&dir.0));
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
        let mut c = FilenameCompleter::new(Some(&dir.0));
        assert_eq!(complete(&mut c, "Foo"), vec!["Foo.md"]);
    }

    #[test]
    fn test_basic_and_empty_completer() {
        let mut c = BasicCompleter::new(vec!["apple", "apricot", "banana"]);
        assert_eq!(c.completions("ap"), vec!["apple", "apricot"]);
        assert_eq!(c.completions("x"), Vec::<String>::new());
        let mut c = EmptyCompleter::new();
        assert!(c.completions("a").is_empty());
    }
}
