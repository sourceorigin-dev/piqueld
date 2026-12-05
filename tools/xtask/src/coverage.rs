//! `just coverage`: which code the native workspace tests run, measured by
//! `cargo llvm-cov`, as an HTML report and a summary per crate. See
//! docs/dev/validation.md for what it leaves out.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::AddAssign;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::Workspace;
use crate::process::exit_code;

impl Workspace {
    /// Runs the tests `just test` runs under coverage instrumentation, writes the
    /// HTML report to target/llvm-cov/html, and prints each crate's totals.
    /// `args` go on to `cargo nextest run`.
    pub(crate) fn coverage(&self, args: &[String]) -> Result<ExitCode> {
        let status = self
            .cargo()
            .args([
                "llvm-cov",
                "nextest",
                "--locked",
                "--workspace",
                "--all-features",
                "--html",
            ])
            .args(args)
            .status()
            .context("run cargo llvm-cov")?;
        if !status.success() {
            return Ok(exit_code(status));
        }
        let export: Export =
            self.cargo_json(&["llvm-cov", "report", "--json", "--summary-only"])?;
        let metadata = self.metadata()?;

        let mut crates = BTreeMap::<&str, Summary>::new();
        let mut total = Summary::default();
        for data in &export.data {
            for file in &data.files {
                let package = metadata
                    .package_of(&file.filename)
                    .with_context(|| {
                        format!("{} is in no workspace crate", file.filename.display())
                    })?
                    .name
                    .as_str();
                *crates.entry(package).or_default() += file.summary;
                total += file.summary;
            }
        }

        println!("\n{:<20} {:>24} {:>24}", "crate", "lines", "functions");
        for (name, summary) in crates.iter().chain([(&"total", &total)]) {
            println!("{name:<20} {:>24} {:>24}", summary.lines, summary.functions);
        }
        println!("\nHTML report: target/llvm-cov/html/index.html");
        Ok(ExitCode::SUCCESS)
    }
}

/// `llvm-cov export --summary-only`, as `cargo llvm-cov report --json` prints it.
#[derive(Deserialize)]
struct Export {
    /// The coverage data, one entry per export.
    data: Vec<Data>,
}

/// The coverage of one export.
#[derive(Deserialize)]
struct Data {
    /// The source files measured.
    files: Vec<File>,
}

/// The coverage of one source file.
#[derive(Deserialize)]
struct File {
    /// The file's path.
    filename: PathBuf,
    /// The file's totals.
    summary: Summary,
}

/// The lines and functions a set of files has, and how many of them the tests ran.
#[derive(Clone, Copy, Default, Deserialize)]
struct Summary {
    /// The lines of code.
    lines: Count,
    /// The functions.
    functions: Count,
}

/// How many of `count` lines or functions the tests ran.
#[derive(Clone, Copy, Default, Deserialize)]
struct Count {
    /// How many there are.
    count: u64,
    /// How many the tests ran.
    covered: u64,
}

impl AddAssign for Summary {
    fn add_assign(&mut self, other: Self) {
        self.lines += other.lines;
        self.functions += other.functions;
    }
}

impl AddAssign for Count {
    fn add_assign(&mut self, other: Self) {
        self.count += other.count;
        self.covered += other.covered;
    }
}

impl fmt::Display for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let permille = (self.covered * 1000).checked_div(self.count).unwrap_or(0);
        let percent = format!("{}.{}%", permille / 10, permille % 10);
        f.pad(&format!("{}/{} {percent:>6}", self.covered, self.count))
    }
}

#[cfg(test)]
mod tests {
    use super::Count;

    #[test]
    fn a_count_shows_its_share_to_a_tenth_of_a_percent_rounded_down() {
        let cases = [
            (0, 0, "0/0   0.0%"),
            (3, 1, "1/3  33.3%"),
            (3, 2, "2/3  66.6%"),
            (3, 3, "3/3 100.0%"),
            (1000, 1, "1/1000   0.1%"),
            (2000, 1, "1/2000   0.0%"),
        ];
        for (count, covered, shown) in cases {
            assert_eq!(Count { count, covered }.to_string(), shown);
        }
        assert_eq!(
            format!(
                "{:>24}",
                Count {
                    count: 4,
                    covered: 1
                }
            ),
            "              1/4  25.0%"
        );
    }
}
