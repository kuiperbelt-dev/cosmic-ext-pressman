//! The user's own printing defaults in `~/.cups/lpoptions`, which `lp`, `lpr` and programs built
//! on libcups apply over the server's. Only the words being changed are touched; the rest of the
//! file is written back as it was.

use std::io;
use std::path::{Path, PathBuf};

/// `$HOME/.cups/lpoptions`.
pub(crate) fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join(".cups/lpoptions"))
}

/// The words of a line, with their quotes. Spaces inside quotes and braces do not part words.
fn words(line: &str) -> Vec<&str> {
    let (mut found, mut start, mut quote, mut depth, mut escaped) =
        (Vec::new(), None, None, 0_u32, false);
    for (at, c) in line.char_indices() {
        if start.is_none() && !c.is_whitespace() {
            start = Some(at);
        }
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '\'' | '"' if quote == Some(c) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(c),
            '{' if quote.is_none() => depth += 1,
            '}' if quote.is_none() => depth = depth.saturating_sub(1),
            c if c.is_whitespace() && quote.is_none() && depth == 0 => {
                if let Some(start) = start.take() {
                    found.push(&line[start..at]);
                }
            }
            _ => {}
        }
    }
    if let Some(start) = start {
        found.push(&line[start..]);
    }
    found
}

/// A line that is about a printer: whether it is the default, the name, and the options.
fn entry(line: &str) -> Option<(bool, &str, Vec<&str>)> {
    let mut words = words(line).into_iter();
    let default = match words.next()? {
        w if w.eq_ignore_ascii_case("Default") => true,
        w if w.eq_ignore_ascii_case("Dest") => false,
        _ => return None,
    };
    let name = words.next()?;
    Some((default, name, words.collect()))
}

fn line(default: bool, name: &str, options: &[&str]) -> String {
    let mut line = String::from(if default { "Default " } else { "Dest " });
    line.push_str(name);
    for option in options {
        line.push(' ');
        line.push_str(option);
    }
    line
}

fn key(option: &str) -> &str {
    option.split_once('=').map_or(option, |(k, _)| k)
}

#[derive(Debug, Default)]
pub(crate) struct Options(String);

impl Options {
    /// An empty one when there is no file. A file that cannot be read is an error, so that it
    /// is never written over.
    pub fn read(path: &Path) -> io::Result<Options> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Options(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Options::default()),
            Err(e) => Err(e),
        }
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("new");
        std::fs::write(&new, &self.0)?;
        std::fs::rename(new, path)
    }

    /// The printer the user chose as default.
    pub fn default_printer(&self) -> Option<&str> {
        let name = self.0.lines().filter_map(entry).find(|e| e.0)?.1;
        name.split('/').next()
    }

    /// The value the user's own choice gives `option` of `printer`.
    pub fn get(&self, printer: &str, option: &str) -> Option<&str> {
        let (_, _, options) = self
            .0
            .lines()
            .filter_map(entry)
            .find(|e| e.1.eq_ignore_ascii_case(printer))?;
        let (_, value) = options.iter().find(|o| key(o) == option)?.split_once('=')?;
        Some(value.trim_matches(['\'', '"']))
    }

    fn map(&mut self, change: impl FnMut(&str) -> Option<String>) {
        self.0 = self
            .0
            .lines()
            .filter_map(change)
            .map(|l| l + "\n")
            .collect();
    }

    /// Drops `remove` from the printer's options and adds `set`, which is `name=value`.
    pub fn change(&mut self, printer: &str, remove: &[&str], set: Option<&str>) {
        let mut found = false;
        self.map(|text| {
            let Some((default, name, mut options)) = entry(text) else {
                return Some(text.into());
            };
            if !name.eq_ignore_ascii_case(printer) {
                return Some(text.into());
            }
            found = true;
            options.retain(|o| !remove.contains(&key(o)) && set.is_none_or(|s| key(s) != key(o)));
            options.extend(set);
            Some(line(default, name, &options))
        });
        if let (false, Some(set)) = (found, set) {
            self.0.push_str(&line(false, printer, &[set]));
            self.0.push('\n');
        }
    }

    pub fn make_default(&mut self, printer: &str) {
        let mut found = false;
        self.map(|text| {
            let Some((default, name, options)) = entry(text) else {
                return Some(text.into());
            };
            let chosen = name.eq_ignore_ascii_case(printer);
            found |= chosen;
            Some(if chosen || default {
                line(chosen, name, &options)
            } else {
                text.into()
            })
        });
        if !found {
            self.0.push_str(&line(true, printer, &[]));
            self.0.push('\n');
        }
    }

    /// Drops every line about `printer` and its instances.
    pub fn forget(&mut self, printer: &str) {
        self.map(|text| {
            let about = entry(text).is_some_and(|(_, name, _)| {
                name.split('/')
                    .next()
                    .is_some_and(|n| n.eq_ignore_ascii_case(printer))
            });
            (!about).then(|| text.into())
        });
    }
}
