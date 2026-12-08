//! `just literals`: code outside tests names each stable string of
//! `piqueld-core`'s [`ApiErrorCode`], [`DiagnosticCode`], [`EventKind`],
//! [`StreamMessage`] and [`DeviceLoginStatus`] by its variant, never as a
//! string literal, nor in single quotes inside one, as SQL quotes values (so
//! prose quoting one, or one next to an apostrophe, counts too). A value
//! that is one plain word, such as `event`, is ordinary text too, so only
//! values with a `_` count. Tests may write the strings, to pin what the API
//! sends; attributes and doc comments are text, so they aren't read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

use anyhow::{Context, Result};
use piqueld_core::api::StreamMessage;
use piqueld_core::auth::DeviceLoginStatus;
use piqueld_core::observability::DiagnosticCode;
use piqueld_core::{ApiErrorCode, EventKind};
use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Lit, LitStr, Meta, Token};

use crate::Workspace;

/// The stable strings checked, each with the variants that name it.
struct Variants(BTreeMap<&'static str, String>);

impl Variants {
    /// Every checked value of the five enums.
    fn new() -> Self {
        let mut variants = BTreeMap::<&'static str, Vec<String>>::new();
        macro_rules! insert {
            ($($enum:ident),+) => {$(
                for variant in $enum::ALL {
                    if variant.as_str().contains('_') {
                        variants
                            .entry(variant.as_str())
                            .or_default()
                            .push(format!("{}::{variant:?}", stringify!($enum)));
                    }
                }
            )+};
        }
        insert!(
            ApiErrorCode,
            DiagnosticCode,
            EventKind,
            StreamMessage,
            DeviceLoginStatus
        );
        Self(
            variants
                .into_iter()
                .map(|(value, names)| (value, names.join(" or ")))
                .collect(),
        )
    }
}

/// A literal that spells a checked value.
struct Finding {
    /// The file, relative to the workspace root.
    path: PathBuf,
    /// Its line.
    line: usize,
    /// The value it spells.
    value: String,
    /// The variants that name the value.
    variants: String,
}

/// One Rust file's walk: the literals outside test code that spell a
/// checked value, and the test modules it declares.
struct Source<'a> {
    /// The file, relative to the workspace root.
    path: &'a Path,
    /// The directory its child modules' files are in, behind the inline
    /// modules the walk is in.
    directory: PathBuf,
    /// The values to look for.
    variants: &'a Variants,
    /// What the walk found.
    findings: Vec<Finding>,
    /// Each test module declared, as its path without an extension: its
    /// file, or the directory of its files.
    test_modules: Vec<PathBuf>,
}

impl<'a> Source<'a> {
    /// Walks `text`, the Rust file at `path`.
    fn walk(path: &'a Path, text: &str, variants: &'a Variants) -> Result<Self> {
        let file = match syn::parse_file(text) {
            Ok(file) => file,
            Err(error) => {
                let span = error.span();
                let location = if span.byte_range().is_empty() {
                    path.display().to_string()
                } else {
                    format!("{}:{}", path.display(), span.start().line)
                };
                return Err(error).with_context(|| format!("parse {location}"));
            }
        };
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        let parent = path.parent().unwrap_or(Path::new(""));
        let directory = if Word::of(stem) == Some(Word::ModuleRoot) {
            parent.to_owned()
        } else {
            parent.join(stem)
        };
        let mut source = Self {
            path,
            directory,
            variants,
            findings: Vec::new(),
            test_modules: Vec::new(),
        };
        if file.attrs.marks_test() {
            source.test_modules.push(source.directory.clone());
        } else {
            source.visit_file(&file);
        }
        Ok(source)
    }

    /// Records `value`, written at `span`, when it is a checked value or
    /// holds one between single quotes, as SQL quotes it, or beside one.
    fn record(&mut self, value: &str, span: Span) {
        for value in value.split('\'') {
            if let Some(variants) = self.variants.0.get(value) {
                self.findings.push(Finding {
                    path: self.path.to_owned(),
                    line: span.start().line,
                    value: value.to_owned(),
                    variants: variants.clone(),
                });
            }
        }
    }

    /// Records the string literals of a macro's `tokens`, skipping
    /// attributes, as a macro's doc comments are.
    fn record_tokens(&mut self, tokens: TokenStream) {
        let mut attribute = false;
        for token in tokens {
            match token {
                TokenTree::Punct(punct) => attribute = punct.as_char() == '#',
                TokenTree::Group(group) => {
                    if !(attribute && group.delimiter() == Delimiter::Bracket) {
                        self.record_tokens(group.stream());
                    }
                    attribute = false;
                }
                TokenTree::Literal(literal) => {
                    if let Lit::Str(text) = Lit::new(literal) {
                        self.record(&text.value(), text.span());
                    }
                    attribute = false;
                }
                TokenTree::Ident(_) => attribute = false,
            }
        }
    }
}

/// Visits each node whose attributes can mark it as test code only when
/// they don't.
macro_rules! skip_test_code {
    ($($visit:ident: $node:ty),+ $(,)?) => {$(
        fn $visit(&mut self, node: &'ast $node) {
            if !node.attrs.marks_test() {
                visit::$visit(self, node);
            }
        }
    )+};
}

impl<'ast> Visit<'ast> for Source<'_> {
    skip_test_code!(
        visit_arm: syn::Arm,
        visit_expr_block: syn::ExprBlock,
        visit_expr_if: syn::ExprIf,
        visit_expr_lit: syn::ExprLit,
        visit_field_value: syn::FieldValue,
        visit_impl_item_const: syn::ImplItemConst,
        visit_impl_item_fn: syn::ImplItemFn,
        visit_impl_item_macro: syn::ImplItemMacro,
        visit_item_const: syn::ItemConst,
        visit_item_fn: syn::ItemFn,
        visit_item_impl: syn::ItemImpl,
        visit_item_macro: syn::ItemMacro,
        visit_item_static: syn::ItemStatic,
        visit_item_trait: syn::ItemTrait,
        visit_local: syn::Local,
        visit_stmt_macro: syn::StmtMacro,
        visit_trait_item_const: syn::TraitItemConst,
        visit_trait_item_fn: syn::TraitItemFn,
        visit_trait_item_macro: syn::TraitItemMacro,
    );

    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let directory = self.directory.join(module.ident.to_string());
        if module.attrs.marks_test() {
            self.test_modules.push(directory);
        } else if let Some((_, items)) = &module.content {
            let outer = std::mem::replace(&mut self.directory, directory);
            for item in items {
                self.visit_item(item);
            }
            self.directory = outer;
        }
    }

    fn visit_lit_str(&mut self, literal: &'ast LitStr) {
        self.record(&literal.value(), literal.span());
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let name = mac
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string());
        if Word::of(name.as_deref().unwrap_or_default()) != Some(Word::StringEnum) {
            self.record_tokens(mac.tokens.clone());
        }
    }
}

/// Attributes, read for whether they mark their item as test code.
trait TestAttributes {
    /// Whether one is a test attribute, such as `#[test]`, `#[tokio::test]`
    /// or `#[wasm_bindgen_test]`, or a `cfg` that holds only in tests.
    fn marks_test(&self) -> bool;
}

impl TestAttributes for [Attribute] {
    fn marks_test(&self) -> bool {
        self.iter().any(|attribute| {
            attribute
                .path()
                .segments
                .last()
                .is_some_and(|segment| segment.ident.to_string().split('_').any(Word::is_test))
                || (attribute.path().is_ident("cfg")
                    && attribute
                        .parse_args::<Meta>()
                        .is_ok_and(|predicate| predicate.requires_test()))
        })
    }
}

/// A `cfg` predicate.
trait Predicate {
    /// Whether it holds only in tests: it requires `test`, or a feature
    /// named for tests, such as `testing`.
    fn requires_test(&self) -> bool;
}

impl Predicate for Meta {
    fn requires_test(&self) -> bool {
        match self {
            Self::Path(path) => path.is_ident("test"),
            Self::List(list) => {
                let Ok(predicates) =
                    list.parse_args_with(Punctuated::<Self, Token![,]>::parse_terminated)
                else {
                    return false;
                };
                if list.path.is_ident("all") {
                    predicates.iter().any(Self::requires_test)
                } else if list.path.is_ident("any") {
                    !predicates.is_empty() && predicates.iter().all(Self::requires_test)
                } else {
                    false
                }
            }
            Self::NameValue(feature) => {
                feature.path.is_ident("feature")
                    && matches!(
                        &feature.value,
                        syn::Expr::Lit(syn::ExprLit { lit: Lit::Str(name), .. })
                            if name.value().split(['-', '_']).any(Word::is_test)
                    )
            }
        }
    }
}

/// A word of Rust source, or of a path to it, that the check recognises.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
    /// `string_enum`, the macro that defines the checked enums.
    StringEnum,
    /// `test`, `tests` or `testing`: a word of a test attribute, a test
    /// module's path or a feature named for tests.
    Test,
    /// `lib`, `main` or `mod`: a file whose child modules sit beside it.
    ModuleRoot,
}

impl FromStr for Word {
    type Err = ();

    fn from_str(word: &str) -> Result<Self, ()> {
        match word {
            "string_enum" => Ok(Self::StringEnum),
            "test" | "tests" | "testing" => Ok(Self::Test),
            "lib" | "main" | "mod" => Ok(Self::ModuleRoot),
            _ => Err(()),
        }
    }
}

impl Word {
    /// `word` as a recognised word, if it is one.
    fn of(word: &str) -> Option<Self> {
        word.parse().ok()
    }

    /// Whether `word` names tests.
    fn is_test(word: &str) -> bool {
        Self::of(word) == Some(Self::Test)
    }

    /// Whether a part of `path`, its extension dropped, names tests, as in
    /// an integration test's or a `tests.rs` module's path.
    fn names_tests(path: &Path) -> bool {
        path.with_extension("")
            .iter()
            .any(|part| part.to_str().is_some_and(Self::is_test))
    }
}

/// What the check found in a set of files.
#[derive(Default)]
struct Literals {
    /// The literals outside test code that spell a checked value.
    findings: Vec<Finding>,
    /// Each test module the files declare, as its path without an
    /// extension.
    test_modules: Vec<PathBuf>,
}

impl Literals {
    /// Adds the walk of one file.
    fn add(&mut self, source: Source<'_>) {
        self.findings.extend(source.findings);
        self.test_modules.extend(source.test_modules);
    }

    /// The findings outside the files of test modules.
    fn outside_tests(self) -> Vec<Finding> {
        let Self {
            findings,
            test_modules,
        } = self;
        findings
            .into_iter()
            .filter(|finding| {
                let module = finding.path.with_extension("");
                !test_modules.iter().any(|test| module.starts_with(test))
            })
            .collect()
    }
}

impl Workspace {
    /// Prints each literal outside tests that spells a checked value; fails
    /// when there is one.
    pub(crate) fn check_literals(&self) -> Result<ExitCode> {
        let variants = Variants::new();
        let files = Self::git(
            &self.root,
            &[
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
                "*.rs",
            ],
        )?;
        let mut literals = Literals::default();
        for path in files
            .lines()
            .map(Path::new)
            .filter(|path| !Word::names_tests(path))
        {
            let text = match std::fs::read_to_string(self.root.join(path)) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("read {}", path.display()));
                }
            };
            literals.add(Source::walk(path, &text, &variants)?);
        }
        let findings = literals.outside_tests();
        for finding in &findings {
            eprintln!(
                "{}:{}: \"{}\" is {}: use the variant (`as_str()` where a string is needed), and bind it as a parameter in SQL",
                finding.path.display(),
                finding.line,
                finding.value,
                finding.variants,
            );
        }
        if findings.is_empty() {
            println!("no stable string is written as a literal");
            Ok(ExitCode::SUCCESS)
        } else {
            Ok(ExitCode::FAILURE)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Literals, Source, Variants};

    #[test]
    fn only_literals_outside_test_code_and_attributes_are_found() {
        let text = r#"
            /// Returns `'not_found'` when missing.
            #[expect(dead_code, reason = "returns 'internal_error' on failure")]
            const A: &str = "operation_failed";
            const B: &str = "-- don't\nSELECT 1 FROM events WHERE kind = 'action_started'";
            fn arms(x: bool) -> &'static str {
                match x {
                    #[cfg(test)]
                    true => "operation_failed",
                    false => "action_failed",
                }
            }
            string_enum! { enum E { A => "secret_saved" } }
            #[cfg(all(test, unix))]
            mod inline { const C: &str = "operation_failed"; }
            #[cfg(test)]
            mod helpers;
            #[wasm_bindgen_test]
            fn browser() { let _ = "operation_failed"; }
            #[cfg(not(test))]
            const D: &str = format!("{}", "branch_synced");
        "#;
        let variants = Variants::new();
        let mut literals = Literals::default();
        let path = Path::new("crates/core/src/lib.rs");
        literals.add(Source::walk(path, text, &variants).expect("the source parses"));
        let helper = "const E: &str = \"operation_failed\";";
        let helpers = Path::new("crates/core/src/helpers/mod.rs");
        literals.add(Source::walk(helpers, helper, &variants).expect("the helper parses"));
        let fixture = Path::new("crates/core/src/fixture.rs");
        literals.add(
            Source::walk(fixture, "#![cfg(test)]\nmod child;", &variants)
                .expect("the fixture parses"),
        );
        let child = Path::new("crates/core/src/fixture/child.rs");
        literals.add(Source::walk(child, helper, &variants).expect("the child parses"));
        let found: Vec<_> = literals
            .outside_tests()
            .into_iter()
            .map(|finding| (finding.line, finding.value))
            .collect();
        let expected = [
            (4, "operation_failed"),
            (5, "action_started"),
            (10, "action_failed"),
            (21, "branch_synced"),
        ]
        .map(|(line, value)| (line, value.to_owned()));
        assert_eq!(found, expected);
    }
}
