//! Checks of the store's SQL migrations, which its build script runs: the
//! rule that new tables are `STRICT`.

/// One migration file.
pub struct Migration<'a> {
    /// Its number, the schema version it upgrades to.
    pub version: u64,
    /// Its file name, such as `0001_schema.sql`.
    pub name: &'a str,
    /// Its SQL.
    pub sql: &'a str,
}

/// Why the migrations fail a check, saying how to fix it.
#[derive(PartialEq, Eq, thiserror::Error)]
pub enum MigrationError {
    /// A new migration creates a table that isn't `STRICT`.
    #[error(
        "{name} creates table {table} without STRICT; end its definition with `) STRICT;`, as every table migration {first_strict:04} or later creates must be"
    )]
    NotStrict {
        /// The migration's file name.
        name: String,
        /// The table.
        table: String,
        /// The first migration the rule applies to.
        first_strict: u64,
    },
}

/// Shows the message, as a build script's `main` prints the error it returns
/// with `Debug`.
impl std::fmt::Debug for MigrationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self}")
    }
}

impl Migration<'_> {
    /// Checks that every table migrations from `first_strict` on create is
    /// `STRICT`. Earlier ones predate the rule.
    ///
    /// # Errors
    /// Returns [`MigrationError::NotStrict`] for the first that isn't.
    pub fn check_strict(migrations: &[Self], first_strict: u64) -> Result<(), MigrationError> {
        for migration in migrations.iter().filter(|m| m.version >= first_strict) {
            if let Some(table) = migration.loose_tables().into_iter().next() {
                return Err(MigrationError::NotStrict {
                    name: migration.name.to_owned(),
                    table,
                    first_strict,
                });
            }
        }
        Ok(())
    }

    /// The tables its `CREATE TABLE` statements create without `STRICT`.
    fn loose_tables(&self) -> Vec<String> {
        code(self.sql)
            .split(';')
            .filter_map(CreateTable::parse)
            .filter(|create| !create.strict)
            .map(|create| create.table)
            .collect()
    }
}

/// A `CREATE TABLE` statement, as far as the `STRICT` rule reads it.
struct CreateTable {
    /// The table it creates, after any `IF NOT EXISTS`.
    table: String,
    /// Whether the table is `STRICT`: the table options after its
    /// definition's last `)` name it, and it isn't `CREATE TABLE … AS
    /// SELECT`, which has no definition.
    strict: bool,
}

impl CreateTable {
    /// Reads a statement of comment-free SQL, or `None` when it creates no
    /// table.
    fn parse(statement: &str) -> Option<Self> {
        let mut words = statement.split_whitespace().map(str::to_ascii_uppercase);
        let create = words.next().as_deref() == Some("CREATE");
        let mut word = words.next()?;
        if matches!(word.as_str(), "TEMP" | "TEMPORARY") {
            word = words.next()?;
        }
        if !create || word != "TABLE" {
            return None;
        }
        let head = statement
            .split_once('(')
            .map_or(statement, |(head, _)| head);
        let selected = head
            .split_whitespace()
            .any(|word| word.eq_ignore_ascii_case("AS"));
        let options = statement
            .rsplit_once(')')
            .map_or("", |(_, options)| options);
        let strict = !selected
            && options
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|option| option.eq_ignore_ascii_case("STRICT"));
        let words: Vec<&str> = statement
            .split(|c: char| c.is_whitespace() || c == '(')
            .filter(|word| !word.is_empty())
            .collect();
        let table = words
            .iter()
            .position(|word| word.eq_ignore_ascii_case("TABLE"));
        let mut rest = words[table.map_or(words.len(), |table| table + 1)..].iter();
        let mut name = rest.next();
        if name.is_some_and(|word| word.eq_ignore_ascii_case("IF")) {
            name = rest.nth(2);
        }
        Some(Self {
            table: name.map_or_else(String::new, |name| (*name).to_owned()),
            strict,
        })
    }
}

/// `sql` without comments, and with single-quoted text blanked out, so
/// keywords, parentheses and `;` inside them don't count.
fn code(sql: &str) -> String {
    let mut code = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                code.push(c);
                for quoted in chars.by_ref() {
                    if quoted == '\'' {
                        break;
                    }
                    code.push(' ');
                }
                code.push(c);
            }
            '-' if chars.peek() == Some(&'-') => {
                chars.by_ref().find(|&c| c == '\n');
                code.push('\n');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                chars.by_ref().find(|&c| {
                    let end = previous == '*' && c == '/';
                    previous = c;
                    end
                });
                code.push(' ');
            }
            c => code.push(c),
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::{Migration, MigrationError};

    #[test]
    fn tables_from_the_first_strict_migration_on_must_be_strict() {
        let migrations = [
            Migration {
                version: 1,
                name: "0001_a.sql",
                sql: "CREATE TABLE old(id INTEGER);",
            },
            Migration {
                version: 2,
                name: "0002_b.sql",
                sql: "-- CREATE TABLE commented(id INTEGER);
                    CREATE TABLE IF NOT EXISTS kept(kind TEXT CHECK(kind IN ('a)', 'b;'))) strict;
                    CREATE TRIGGER t AFTER INSERT ON kept BEGIN DELETE FROM kept; END;
                    CREATE TABLE loose(id INTEGER) WITHOUT ROWID;
                    CREATE TABLE copied AS SELECT abs(1) AS strict;",
            },
        ];
        assert_eq!(migrations[1].loose_tables(), ["loose", "copied"]);
        assert_eq!(
            Migration::check_strict(&migrations, 2),
            Err(MigrationError::NotStrict {
                name: "0002_b.sql".into(),
                table: "loose".into(),
                first_strict: 2,
            })
        );
    }
}
