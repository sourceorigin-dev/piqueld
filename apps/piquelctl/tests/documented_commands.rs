//! Parses the `piquelctl` commands the repository shows with the real command
//! tree: those in Markdown files, and in the string literals and doc comments
//! under `apps/` and `crates/`, except in `tests` directories and the generated
//! command reference.
//!
//! `just ctl` counts as `piquelctl`, and inline code may leave the program out,
//! as in `env show`. A command in a code block must be complete; one in inline
//! code or a sentence may leave out required arguments. `<name>`, `NAME`,
//! `{name}` and `$name` stand for any value, `a|b` for either word, and `[…]`
//! for optional arguments.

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

/// The words that follow "piquelctl" where a sentence names the program.
const PROSE: [&str; 13] = [
    "commands",
    "comes",
    "connects",
    "continues",
    "in",
    "logins",
    "modules",
    "on",
    "opens",
    "printed",
    "snapshot",
    "stops",
    "waits",
];

#[test]
fn every_command_shown_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut shown = Shown::new();
    for file in files(&root) {
        let source = std::fs::read_to_string(root.join(&file)).expect("the file is read");
        shown.read(file, &source);
    }
    println!("{} commands checked", shown.checked);
    assert!(
        shown.wrong.is_empty(),
        "{} of the {} `piquelctl` commands shown are wrong. Correct each one. Where a sentence only \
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
lst`, `env shw` or piquelctl tokens. Not `piquelctl` reads, `piquelctl app` or `env show`.

```console
$ sudo piquelctl app list | piquelctl app show
piquelctl app lst
$ piquelctl app logs notes \
  --srvice web
$ just ctl app show <name> # comment
$ piquelctl preview wait <app> <preview> --ready runtime|route
```
",
    );
    shown.read(
        "hint.rs".to_owned(),
        r#"
/// Run
/// `piquelctl dns refrsh`.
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
            "guide.md:3: `piquelctl tokens`",
            "guide.md:6: `piquelctl app show`",
            "guide.md:7: `piquelctl app lst`",
            "guide.md:8: `piquelctl app logs notes --srvice web`",
            "guide.md:11: `piquelctl preview wait <app> <preview> --ready route`",
            "hint.rs:3: `piquelctl dns refrsh`",
            "hint.rs:4: `piquelctl login --urll {}`",
        ]
    );
}

/// The Markdown and Rust files to read, relative to the repository's `root`.
fn files(root: &Path) -> Vec<String> {
    let output = Command::new("git")
        .args(["grep", "--untracked", "-lz", "-e", "", "--"])
        .args(["*.md", "apps/*.rs", "crates/*.rs"])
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
            tree: piquelctl::command(),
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

    /// Reads the string literals and doc comments of `tokens`.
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
                        self.markdown(text.value().lines().map(|text| (text, line)));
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

    /// Reads a code block. The lines that run `piquelctl` are complete commands;
    /// in a block with `$ ` prompts, only those after one are. The others are
    /// read as prose.
    fn code(&mut self, block: &Text) {
        let prompted = block
            .text
            .lines()
            .any(|line| line.trim_start().starts_with("$ "));
        let joined = block.text.replace("\\\n", "  ");
        let mut start = 0;
        for text in joined.split_inclusive('\n') {
            let line = block.line(start);
            start += text.len();
            let command = text.trim();
            if (!prompted || command.starts_with("$ ")) && named(command).any(|found| found.runs) {
                self.shell(command, line, true);
            } else {
                let mut prose = Text::default();
                prose.push(text, line);
                self.prose(&prose);
            }
        }
    }

    /// Reads prose: the inline code in it, and the commands its sentences name.
    fn prose(&mut self, prose: &Text) {
        let mut start = 0;
        for (index, text) in prose.text.split('`').enumerate() {
            if index % 2 == 1 {
                if self.omits_program(text) {
                    self.shell(&format!("piquelctl {text}"), prose.line(start), false);
                }
                self.shell(text, prose.line(start), false);
            } else {
                for found in named(text) {
                    self.sentence(found.rest, prose.line(start + found.at));
                }
            }
            start += text.len() + 1;
        }
    }

    /// Whether inline code is a command without its `piquelctl`, such as
    /// `env show`: the name of a group of commands, then a lowercase word.
    fn omits_program(&self, code: &str) -> bool {
        let mut words = code.split_whitespace();
        words
            .next()
            .filter(|group| !ALSO_PIQUELD.contains(group))
            .and_then(|group| self.tree.find_subcommand(group))
            .is_some_and(clap::Command::is_subcommand_required_set)
            && words
                .next()
                .is_some_and(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
    }

    /// Checks the commands that shell `text` runs, each up to a pipe,
    /// redirection or separator, and as [`Self::parse`] takes `complete`.
    /// `piquelctl` as another command's argument is read as in a sentence.
    fn shell(&mut self, text: &str, line: usize, complete: bool) {
        for found in named(text) {
            if !found.runs {
                self.sentence(found.rest, line);
                continue;
            }
            let Some(words) = shlex::split(found.rest) else {
                self.report(found.rest, line, "its quotes don't match");
                continue;
            };
            let mut arguments = Vec::new();
            for word in words {
                if ["|", "||", "&&", ";", "<", ">", "&"].contains(&word.as_str())
                    || word.starts_with("<<")
                {
                    break;
                }
                let last = word.ends_with(';') || (word.ends_with(')') && !word.contains('('));
                arguments.push(if last {
                    word[..word.len() - 1].to_owned()
                } else {
                    word
                });
                if last {
                    break;
                }
            }
            self.command(&arguments, line, complete);
        }
    }

    /// Checks the command a sentence names, where `rest` is the text after the
    /// program: the words that name commands, then options and placeholders, up
    /// to punctuation. Checks nothing if the first word is in [`PROSE`] or
    /// starts with anything but a lowercase letter.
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
            if let Some(subcommand) = command.find_subcommand(name) {
                command = subcommand;
            } else if !command.is_subcommand_required_set()
                && !name.starts_with('-')
                && !placeholder(name)
            {
                break;
            }
            arguments.push(name.to_owned());
            if name != word {
                break;
            }
        }
        self.command(&arguments, line, false);
    }

    /// Parses `piquelctl` with `arguments`, once for each choice of `a|b`, and
    /// reports each wrong one at `line`. `complete` is as for [`Self::parse`].
    fn command(&mut self, arguments: &[String], line: usize, complete: bool) {
        let mut commands = vec![vec!["piquelctl".to_owned()]];
        for argument in arguments {
            let argument = argument
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim_end_matches("...");
            let choices: Vec<_> = match argument.split_once('{') {
                Some((name, _))
                    if name.starts_with(|c: char| c.is_ascii_lowercase() || c == '-') =>
                {
                    vec![name]
                }
                _ if placeholder(argument) => vec![argument],
                _ => argument.split('|').collect(),
            };
            commands = commands
                .iter()
                .flat_map(|command| {
                    choices.iter().map(|choice| {
                        let mut command = command.clone();
                        command.push((*choice).to_owned());
                        command
                    })
                })
                .collect();
        }
        for command in commands {
            self.checked += 1;
            if let Err(error) = self.parse(&command, complete) {
                self.report(&command[1..].join(" "), line, &error);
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

    /// Parses `command`, which starts with the program, or returns clap's report
    /// of what is wrong with it. A placeholder is accepted as any value or
    /// subcommand, and, unless `complete`, a missing argument or subcommand too.
    fn parse(&mut self, command: &[String], complete: bool) -> Result<(), String> {
        let mut relaxed: Option<clap::Command> = None;
        let mut refused = String::new();
        loop {
            let tree = relaxed.as_mut().unwrap_or(&mut self.tree);
            let Err(error) = tree.try_get_matches_from_mut(command) else {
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
                | ErrorKind::MissingSubcommand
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
                            || command.iter().any(|word| placeholder(word)),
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

/// One of [`PROGRAMS`] in a text, with something after it.
struct Found<'a> {
    /// Where it is.
    at: usize,
    /// What follows it.
    rest: &'a str,
    /// Whether a shell would run it there, rather than pass it as an argument.
    runs: bool,
}

/// Finds [`PROGRAMS`] in `text`, as whole words with something after them.
fn named(text: &str) -> impl Iterator<Item = Found<'_>> {
    let programs = PROGRAMS
        .into_iter()
        .flat_map(|name| text.match_indices(name));
    programs.filter_map(|(at, name)| {
        let before = &text[..at];
        let rest = &text[at + name.len()..];
        let before_command = before.trim_end().trim_end_matches("sudo").trim_end();
        (!before.ends_with(|c: char| c.is_alphanumeric() || "-_/.".contains(c))
            && rest.starts_with(char::is_whitespace)
            && !rest.trim().is_empty())
        .then_some(Found {
            at,
            rest,
            runs: ["", "$"].contains(&before_command)
                || ["|", "$(", "&&", ";"]
                    .iter()
                    .any(|end| before_command.ends_with(end)),
        })
    })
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
