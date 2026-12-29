//! Parses the `piquelctl` commands the repository shows with the real command
//! tree: those in Markdown files, and in the string literals and doc comments
//! under `apps/` and `crates/`, except in `tests` directories and the generated
//! command reference.
//!
//! `just ctl` counts as `piquelctl`, and inline code may leave the program out,
//! as in `env show`. A command in a code block must be complete; one in inline
//! code, or without backticks in a string literal, may leave out required
//! arguments. `<name>`, `NAME`, `{name}` and `$name` stand for any value,
//! `a|b` for either word, and `[…]` for optional arguments.

#![expect(
    clippy::expect_used,
    reason = "Integration tests and their helpers fail the test by panicking."
)]

use clap::error::{ContextKind, ContextValue, ErrorKind};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::{fmt::Write as _, path::Path, process::Command};

/// What runs `piquelctl`.
const PROGRAMS: [&str; 2] = ["piquelctl", "just ctl"];

const GENERATED_REFERENCE: &str = "docs/user/reference/cli-commands.md";

/// The groups of commands whose name is also a `piqueld` command.
const ALSO_PIQUELD: [&str; 1] = ["update"];

/// The words that follow "piquelctl" where a string literal only names the
/// program.
const PROSE: [&str; 10] = [
    "comes",
    "commands",
    "connects",
    "continues",
    "logins",
    "on",
    "printed",
    "snapshot",
    "stops",
    "waits",
];

#[test]
fn every_command_shown_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut shown = Shown::new();
    for (path, least) in [("*.md", 700), ("apps/*.rs", 200), ("crates/*.rs", 50)] {
        let before = shown.checked;
        for file in files(&root, path) {
            let source = std::fs::read_to_string(root.join(&file)).expect("the file is read");
            shown.read(file, &source);
        }
        let found = shown.checked - before;
        println!("{found} commands checked in {path}");
        assert!(
            found >= least,
            "found {found} commands in {path}, not {least} or more"
        );
    }
    assert!(
        shown.wrong.is_empty(),
        "{} of the {} `piquelctl` commands shown are wrong. Correct each one. Where a string only \
         names the program, put it in backticks, or add the word after it to `PROSE`.\n\n{}",
        shown.wrong.len(),
        shown.checked,
        shown.wrong.join("\n")
    );
}

#[test]
fn wrong_commands_are_reported_where_they_are() {
    let mut shown = Shown::new();
    shown.read(
        "guide.md".to_owned(),
        r"
Run `piquelctl app
lst`, `env shw` or `token create|revkoe`. Not `piquelctl` reads, `piquelctl app` or `env show`.

| piquelctl command | a |
| --- | --- |
| piquelctl version | b |

1. Print the version:

   ```console
   $ piquelctl verson
   piquelctl 0.2.0
   ```

```console
$ sudo piquelctl app list 2>/dev/null | piquelctl app show
$ piquelctl app logs notes \
  --srvice web
$ just ctl app show <name> # comment
$ piquelctl preview wait <app> <preview> --ready runtime|route
$ piquelctl app list && piquelctl app lst; echo done
```
",
    );
    shown.read(
        "hint.rs".to_owned(),
        r#"
/// Run
/// `piquelctl dns refrsh`.
const HINT: &str = "Use piquelctl account list|acess to see who can sign in.";
fn hint() { view! { <p>{format!("piquelctl setup{flag}, then piquelctl login --urll {}", url)}</p> } }
"#,
    );
    let places: Vec<_> = shown
        .wrong
        .iter()
        .map(|report| report.lines().next().expect("a place"))
        .collect();
    assert_eq!(
        places,
        [
            "guide.md:2: `piquelctl app lst`",
            "guide.md:3: `piquelctl env shw`",
            "guide.md:3: `piquelctl token revkoe`",
            "guide.md:12: `piquelctl verson`",
            "guide.md:17: `piquelctl app show`",
            "guide.md:18: `piquelctl app logs notes --srvice web`",
            "guide.md:21: `piquelctl preview wait <app> <preview> --ready route`",
            "guide.md:22: `piquelctl app lst`",
            "hint.rs:3: `piquelctl dns refrsh`",
            "hint.rs:4: `piquelctl account acess`",
            "hint.rs:5: `piquelctl login --urll {}`",
        ]
    );
}

/// The files to read of those matching `path`, relative to the repository's
/// `root`.
fn files(root: &Path, path: &str) -> Vec<String> {
    let output = Command::new("git")
        .args(["grep", "--untracked", "-lz", "-e", "", "--", path])
        .args([":!*/tests/*", &format!(":!{GENERATED_REFERENCE}")])
        .current_dir(root)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .expect("paths are UTF-8")
        .split_terminator('\0')
        .map(str::to_owned)
        .collect()
}

/// Lines of a file, with their numbers in it.
#[derive(Default)]
struct Text {
    text: String,
    /// Where each line starts in `text`, and its number in the file.
    lines: Vec<(usize, usize)>,
}

impl Text {
    /// Adds the line `text`, numbered `line` in the file.
    fn push(&mut self, text: &str, line: usize) {
        self.lines.push((self.text.len(), line));
        self.text.push_str(text);
        self.text.push('\n');
    }

    /// The number, in the file, of the line that holds the byte of `text` at
    /// `offset`.
    fn line(&self, offset: usize) -> usize {
        let after = self.lines.partition_point(|&(start, _)| start <= offset);
        self.lines[after - 1].1
    }
}

/// Checks the commands files show, collecting a report of each wrong one.
struct Shown {
    /// The command tree of `piquelctl`.
    tree: clap::Command,
    /// The file being read.
    file: String,
    /// How many commands were parsed.
    checked: usize,
    /// A report of each wrong one: its place, the command and what is wrong.
    wrong: Vec<String>,
}

impl Shown {
    fn new() -> Self {
        Self {
            tree: piquelctl::command().no_binary_name(true),
            file: String::new(),
            checked: 0,
            wrong: Vec::new(),
        }
    }

    /// Checks the commands in the `source` of `file`: Rust if its name ends in
    /// `.rs`, else Markdown.
    fn read(&mut self, file: String, source: &str) {
        let rust = Path::new(&file).extension() == Some("rs".as_ref());
        self.file = file;
        if rust {
            self.rust(source.parse().expect("the source is Rust"));
        } else {
            self.markdown(source.lines().zip(1..));
        }
    }

    /// Reads the string literals and doc comments of `tokens`. A command in a
    /// literal is reported at the line the literal starts on.
    fn rust(&mut self, tokens: TokenStream) {
        let mut docs: Vec<(String, usize)> = Vec::new();
        for token in tokens {
            let line = token.span().start().line;
            match token {
                TokenTree::Punct(punct) if matches!(punct.as_char(), '#' | '!') => continue,
                TokenTree::Group(group) => {
                    if group.delimiter() == Delimiter::Bracket
                        && let Ok(doc) = syn::parse2::<syn::MetaNameValue>(group.stream())
                        && doc.path.is_ident("doc")
                        && let syn::Expr::Lit(syn::ExprLit {
                            lit: syn::Lit::Str(text),
                            ..
                        }) = doc.value
                    {
                        docs.push((text.value(), line));
                        continue;
                    }
                    self.rust(group.stream());
                }
                TokenTree::Literal(literal) => {
                    if let Ok(text) = syn::parse2::<syn::LitStr>(TokenTree::from(literal).into()) {
                        let text = text.value();
                        self.markdown(text.lines().map(|text| (text, line)));
                        for (_, rest) in text.split('`').step_by(2).flat_map(named) {
                            self.sentence(rest, line);
                        }
                    }
                }
                _ => {}
            }
            self.docs(&mut docs);
        }
        self.docs(&mut docs);
    }

    /// Reads the doc comment gathered in `docs`, and empties it.
    fn docs(&mut self, docs: &mut Vec<(String, usize)>) {
        self.markdown(
            docs.iter()
                .flat_map(|(text, line)| text.lines().zip(*line..)),
        );
        docs.clear();
    }

    /// Reads Markdown `lines`, each with its line number.
    fn markdown<'a>(&mut self, lines: impl Iterator<Item = (&'a str, usize)>) {
        let (mut prose, mut code, mut fenced) = (Text::default(), Text::default(), false);
        for (text, line) in lines {
            if text.trim_start().starts_with("```") {
                fenced = !fenced;
                self.prose(&std::mem::take(&mut prose));
                self.code(&std::mem::take(&mut code));
            } else if fenced {
                code.push(text, line);
            } else if text.trim().is_empty() {
                self.prose(&std::mem::take(&mut prose));
            } else {
                prose.push(text, line);
            }
        }
        self.prose(&prose);
        self.code(&code);
    }

    /// Reads a code block: the complete commands its lines run, and the inline
    /// code in it, as in a comment. In a block with `$ ` prompts, the lines
    /// without one are output.
    fn code(&mut self, block: &Text) {
        self.prose(block);
        let joined = block.text.replace("\\\n", "  ");
        let prompt = |line: &str| line.trim_start().starts_with("$ ");
        let prompted = joined.lines().any(prompt);
        let mut start = 0;
        for text in joined.split_inclusive('\n') {
            if !prompted || prompt(text) {
                self.shell(text, block.line(start), true);
            }
            start += text.len();
        }
    }

    /// Reads the inline code of `prose`.
    fn prose(&mut self, prose: &Text) {
        let mut start = 0;
        for (index, text) in prose.text.split('`').enumerate() {
            if index % 2 == 1 {
                let program = if self.omits_program(text) {
                    "piquelctl "
                } else {
                    ""
                };
                self.shell(&format!("{program}{text}"), prose.line(start), false);
            }
            start += text.len() + 1;
        }
    }

    /// Whether inline code is a command without its `piquelctl`, such as
    /// `env show`: the name of a group of commands, then a lowercase word or a
    /// choice of them.
    fn omits_program(&self, code: &str) -> bool {
        let mut words = code.split_whitespace();
        words
            .next()
            .filter(|group| !ALSO_PIQUELD.contains(group))
            .and_then(|group| self.tree.find_subcommand(group))
            .is_some_and(clap::Command::is_subcommand_required_set)
            && words
                .next()
                .is_some_and(|word| word.split('|').all(lowercase))
    }

    /// Checks the commands that shell `text` runs, each up to a pipe,
    /// redirection or separator. `complete` is as for [`Self::parse`].
    fn shell(&mut self, text: &str, line: usize, complete: bool) {
        for (_, rest) in named(text).filter(|&(before, _)| runs(before)) {
            let Some(words) = shlex::split(rest) else {
                self.report(rest, line, "its quotes don't match");
                continue;
            };
            let mut arguments = Vec::new();
            for word in &words {
                let redirection = word.trim_start_matches(|c: char| c.is_ascii_digit());
                if ["|", "||", "&&", ";", "&", "<"].contains(&word.as_str())
                    || word.starts_with("<<")
                    || redirection.starts_with('>')
                {
                    break;
                }
                let last = word.ends_with(';') || (word.ends_with(')') && !word.contains('('));
                let word = if last { &word[..word.len() - 1] } else { word };
                arguments.push(word.trim_matches(['[', ']']));
                if last {
                    break;
                }
            }
            self.command(arguments, line, complete);
        }
    }

    /// Checks the command a string literal names in a sentence, where `rest` is
    /// the text after the program: the words that name commands, then options
    /// and placeholders, up to punctuation. Checks nothing if the first word is
    /// in [`PROSE`] or starts with anything but a lowercase letter.
    fn sentence(&mut self, rest: &str, line: usize) {
        let mut command = &self.tree;
        let mut arguments = Vec::new();
        for word in rest.split_whitespace() {
            let end = word
                .find([',', ';', ':', ')', ']', '"'])
                .unwrap_or(word.len());
            let name = word[..end].trim_end_matches('.');
            if arguments.is_empty()
                && (PROSE.contains(&name) || !name.starts_with(|c: char| c.is_ascii_lowercase()))
            {
                return;
            }
            let first = name.split('|').next().unwrap_or(name);
            if let Some(subcommand) = command.find_subcommand(first) {
                command = subcommand;
            } else if !command.is_subcommand_required_set()
                && !name.starts_with('-')
                && !placeholder(name)
            {
                break;
            }
            arguments.push(name);
            if name != word {
                break;
            }
        }
        self.command(arguments, line, false);
    }

    /// Parses `piquelctl` with `arguments`, once for each word of the first
    /// `a|b`, and reports each wrong command at `line`. An argument that ends in
    /// a `format!` hole, as in `--local{slot}`, is read without it. `complete` is
    /// as for [`Self::parse`].
    fn command(&mut self, mut arguments: Vec<&str>, line: usize, complete: bool) {
        for argument in &mut arguments {
            if let Some((name, _)) = argument.split_once('{')
                && lowercase(name)
            {
                *argument = name;
            }
        }
        let choice = arguments
            .iter()
            .position(|word| word.contains('|') && word.split('|').all(lowercase));
        for word in choice.map_or("", |at| arguments[at]).split('|') {
            if let Some(at) = choice {
                arguments[at] = word;
            }
            self.checked += 1;
            if let Err(error) = self.parse(&arguments, complete) {
                self.report(&arguments.join(" "), line, &error);
            }
        }
    }

    /// Reports the `command` at `line` as wrong, for the reason `error`.
    fn report(&mut self, command: &str, line: usize, error: &str) {
        let mut report = format!("{}:{line}: `piquelctl {}`\n", self.file, command.trim());
        for line in error.trim().lines() {
            writeln!(report, "    {line}").expect("a string is written");
        }
        self.wrong.push(report);
    }

    /// Parses `piquelctl` with `arguments`, or returns clap's report of what is
    /// wrong with them. A placeholder is accepted as any value or subcommand,
    /// and, unless `complete`, a missing argument or subcommand too.
    fn parse(&mut self, arguments: &[&str], complete: bool) -> Result<(), String> {
        let mut relaxed: Option<clap::Command> = None;
        let mut refused = String::new();
        loop {
            let tree = relaxed.as_mut().unwrap_or(&mut self.tree);
            let Err(error) = tree.try_get_matches_from_mut(arguments) else {
                return Ok(());
            };
            let report = error.to_string();
            let value = |kind| match error.get(kind) {
                Some(ContextValue::String(value)) => Some(value.as_str()),
                _ => None,
            };
            match error.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => return Ok(()),
                ErrorKind::MissingRequiredArgument
                | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                    if !complete =>
                {
                    return Ok(());
                }
                ErrorKind::InvalidSubcommand
                    if value(ContextKind::InvalidSubcommand).is_some_and(placeholder) =>
                {
                    return Ok(());
                }
                ErrorKind::InvalidValue
                    if !complete && value(ContextKind::InvalidValue) == Some("") =>
                {
                    return Ok(());
                }
                ErrorKind::InvalidValue | ErrorKind::ValueValidation
                    if report != refused
                        && value(ContextKind::InvalidValue).map_or_else(
                            || arguments.iter().any(|word| placeholder(word)),
                            placeholder,
                        ) =>
                {
                    let mut tree = tree.clone();
                    tree.build();
                    relaxed = Some(accept_any(tree, &report));
                    refused = report;
                }
                _ => return Err(report),
            }
        }
    }
}

/// Finds [`PROGRAMS`] in `text`, as whole words with something after them, and
/// returns what is before and after each.
fn named(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let programs = PROGRAMS
        .into_iter()
        .flat_map(|name| text.match_indices(name));
    programs
        .map(|(at, name)| (&text[..at], &text[at + name.len()..]))
        .filter(|(before, rest)| {
            !before.ends_with(|c: char| c.is_alphanumeric() || "-_/.".contains(c))
                && rest.starts_with(char::is_whitespace)
                && !rest.trim().is_empty()
        })
}

/// Whether a shell runs the command that follows `before`, rather than pass it
/// as an argument.
fn runs(before: &str) -> bool {
    let before = before.trim_end().trim_end_matches("sudo").trim();
    ["", "$"].contains(&before)
        || ["|", "$(", "&&", ";"]
            .iter()
            .any(|end| before.ends_with(end))
}

/// Whether `word` is one of lowercase letters and hyphens.
fn lowercase(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c == '-')
}

/// Whether `word` stands for a value: `<name>`, `NAME`, `{name}`, `$name` or `…`.
fn placeholder(word: &str) -> bool {
    word.contains(['<', '{', '$', '…'])
        || (word.contains(|c: char| c.is_ascii_uppercase())
            && !word.contains(|c: char| c.is_ascii_lowercase()))
}

/// `command` with any value accepted for the argument that clap's `report`
/// refuses the value of.
fn accept_any(command: clap::Command, report: &str) -> clap::Command {
    command
        .mut_args(|argument| {
            if report.contains(&format!(" for '{argument}'")) {
                argument.value_parser(clap::builder::StringValueParser::new())
            } else {
                argument
            }
        })
        .mut_subcommands(|subcommand| accept_any(subcommand, report))
}
