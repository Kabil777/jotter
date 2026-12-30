//! Magic command parsing (`%%bash`, `%%sh`, `%%sql`, `%sql`, `%bash`, `!cmd`),
//! SQL dialect/DSN resolution, native execution, and Python DB connector codegen.
#![allow(dead_code)]

use std::{collections::HashMap, path::PathBuf, process::Stdio};

use serde_json::json;
use sqlparser::{
    ast::{Expr, SelectItem, SetExpr, Statement, TableFactor},
    dialect::{
        DatabricksDialect, Dialect, DuckDbDialect, MySqlDialect, PostgreSqlDialect, SQLiteDialect,
        SnowflakeDialect,
    },
    parser::Parser,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
};

use crate::kernel::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MagicKind {
    Bash,
    Sh,
    Sql,
}

impl MagicKind {
    pub fn lang(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Sh => "sh",
            Self::Sql => "sql",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SqlDialect {
    Sqlite,
    DuckDb,
    Postgres,
    Mysql,
    Databricks,
    Snowflake,
}

impl SqlDialect {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::DuckDb => "duckdb",
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Databricks => "databricks",
            Self::Snowflake => "snowflake",
        }
    }

    /// Dialect-specific SQL keywords, functions, and types appended to the ANSI core.
    pub fn extra_keywords(self) -> &'static [&'static str] {
        match self {
            Self::Sqlite => &[
                "PRAGMA", "WITHOUT ROWID", "STRICT", "AUTOINCREMENT", "UPSERT",
                "ON CONFLICT", "DO NOTHING", "DO UPDATE SET", "RETURNING",
                "JSON_EXTRACT(", "JSON_TYPE(", "JSON_ARRAY(", "JSON_OBJECT(",
                "GROUP_CONCAT(", "STRING_AGG(", "STRFTIME(", "DATETIME(", "JULIANDAY(",
                "IIF(", "TYPEOF(", "INSTR(", "PRINTF(", "TOTAL(",
                "INTEGER", "REAL", "TEXT", "BLOB",
            ],
            Self::DuckDb => &[
                "READ_CSV(", "READ_CSV_AUTO(", "READ_PARQUET(", "READ_JSON(", "READ_JSON_AUTO(",
                "SUMMARIZE", "DESCRIBE", "PIVOT", "UNPIVOT", "QUALIFY", "EXCLUDE", "REPLACE",
                "ILIKE", "SIMILAR TO", "COPY", "EXPORT DATABASE", "IMPORT DATABASE",
                "INSTALL", "LOAD", "ATTACH", "DETACH", "CREATE SECRET",
                "DATE_TRUNC(", "DATE_PART(", "EPOCH(", "STRFTIME(", "STRPTIME(",
                "LIST_AGG(", "ARRAY_AGG(", "STRING_AGG(", "REGEXP_MATCHES(", "REGEXP_EXTRACT(",
                "STRUCT_PACK(", "LIST_VALUE(", "UNNEST(", "GENERATE_SERIES(", "RANGE(",
                "TRY_CAST(", "APPROX_COUNT_DISTINCT(", "QUANTILE_CONT(", "MEDIAN(",
                "VARCHAR", "BIGINT", "DOUBLE", "BOOLEAN", "TIMESTAMP", "STRUCT", "LIST",
            ],
            Self::Postgres => &[
                "ILIKE", "SIMILAR TO", "RETURNING", "ON CONFLICT", "DO NOTHING", "DO UPDATE SET",
                "LATERAL", "DISTINCT ON", "QUALIFY", "EXPLAIN ANALYZE", "FETCH FIRST",
                "GENERATE_SERIES(", "ARRAY_AGG(", "STRING_AGG(", "JSONB_BUILD_OBJECT(",
                "JSONB_EXTRACT_PATH_TEXT(", "JSON_AGG(", "TO_CHAR(", "TO_DATE(",
                "DATE_TRUNC(", "DATE_PART(", "AGE(", "NOW()", "REGEXP_MATCH(", "REGEXP_REPLACE(",
                "UNNEST(", "ANY(", "ALL(", "FILTER (WHERE",
                "JSONB", "JSON", "UUID", "TIMESTAMPTZ", "SERIAL", "BIGSERIAL", "TEXT", "BYTEA",
            ],
            Self::Mysql => &[
                "SHOW TABLES", "SHOW DATABASES", "SHOW COLUMNS", "SHOW CREATE TABLE", "DESCRIBE",
                "ON DUPLICATE KEY UPDATE", "INSERT IGNORE", "REPLACE INTO", "AUTO_INCREMENT",
                "GROUP_CONCAT(", "JSON_EXTRACT(", "JSON_UNQUOTE(", "JSON_OBJECT(",
                "DATE_FORMAT(", "STR_TO_DATE(", "DATEDIFF(", "TIMESTAMPDIFF(", "NOW()",
                "IFNULL(", "IF(", "REGEXP_LIKE(", "REGEXP_REPLACE(", "LOCATE(",
                "VARCHAR", "BIGINT", "DECIMAL", "DATETIME", "JSON", "TINYINT",
            ],
            Self::Databricks => &[
                "USE CATALOG", "USE SCHEMA", "SHOW CATALOGS", "SHOW SCHEMAS", "SHOW TABLES",
                "SHOW VOLUMES", "DESCRIBE DETAIL", "DESCRIBE HISTORY", "DESCRIBE EXTENDED",
                "OPTIMIZE", "ZORDER BY", "VACUUM", "MERGE INTO", "USING",
                "WHEN MATCHED THEN", "WHEN NOT MATCHED THEN", "CREATE OR REPLACE TABLE",
                "CREATE OR REPLACE VIEW", "DELTA", "QUALIFY", "LATERAL VIEW EXPLODE(",
                "READ_FILES(", "FROM_JSON(", "TO_JSON(", "GET_JSON_OBJECT(",
                "EXPLODE(", "FLATTEN(", "COLLECT_LIST(", "COLLECT_SET(", "ARRAY_AGG(",
                "DATE_TRUNC(", "DATE_FORMAT(", "TO_TIMESTAMP(", "TRY_CAST(", "NVL(", "IFF(",
                "REGEXP_EXTRACT(", "REGEXP_REPLACE(", "SPLIT(", "SIZE(", "STRUCT(", "MAP(",
                "STRING", "BIGINT", "DOUBLE", "TIMESTAMP", "ARRAY", "MAP", "STRUCT",
            ],
            Self::Snowflake => &[
                "USE WAREHOUSE", "USE DATABASE", "USE SCHEMA", "USE ROLE",
                "SHOW WAREHOUSES", "SHOW DATABASES", "SHOW SCHEMAS", "SHOW TABLES", "SHOW STAGES",
                "DESCRIBE TABLE", "COPY INTO", "MERGE INTO", "USING",
                "WHEN MATCHED THEN", "WHEN NOT MATCHED THEN", "CREATE OR REPLACE TABLE",
                "QUALIFY", "FLATTEN(", "LATERAL FLATTEN(", "PARSE_JSON(", "OBJECT_CONSTRUCT(",
                "ARRAY_AGG(", "LISTAGG(", "IFF(", "NVL(", "ZEROIFNULL(", "NULLIFZERO(",
                "TRY_CAST(", "TRY_TO_NUMBER(", "TRY_TO_TIMESTAMP(", "DATE_TRUNC(", "DATEADD(",
                "DATEDIFF(", "TO_VARCHAR(", "REGEXP_SUBSTR(", "REGEXP_REPLACE(",
                "CLONE", "AT(OFFSET =>", "BEFORE(STATEMENT =>",
                "VARIANT", "OBJECT", "ARRAY", "NUMBER", "VARCHAR", "TIMESTAMP_NTZ", "TIMESTAMP_LTZ",
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SqlEngine {
    #[default]
    Auto,
    Native,
    Python,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SqlFlags {
    pub dsn: Option<String>,
    pub limit: Option<usize>,
    pub no_header: bool,
    pub out_var: Option<String>,
    pub engine: SqlEngine,
    pub connect_cmd: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellMagic<'a> {
    pub kind: MagicKind,
    pub args: &'a str,
    pub body: &'a str,
}

/// Parse a `%%bash`, `%%sh`, or `%%sql` cell magic header on the first line.
pub fn parse_cell_magic(source: &str) -> Option<CellMagic<'_>> {
    let (first, body) = match source.find('\n') {
        Some(pos) => (&source[..pos], &source[pos + 1..]),
        None => (source, ""),
    };
    let trimmed = first.trim_start().trim_end_matches('\r');
    let rest = trimmed.strip_prefix("%%")?;
    let (name, args) = match rest.find(char::is_whitespace) {
        Some(i) => (&rest[..i], rest[i..].trim()),
        None => (rest, ""),
    };
    let kind = match name {
        "bash" => MagicKind::Bash,
        "sh" => MagicKind::Sh,
        "sql" => MagicKind::Sql,
        _ => return None,
    };
    Some(CellMagic { kind, args, body })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMagic<'a> {
    Bash(&'a str),
    Sh(&'a str),
    Sql { args: &'a str, query: &'a str },
}

/// Parse a standalone single-line magic cell (`%bash ...`, `%sh ...`, `!cmd`, `%sql ...`).
pub fn parse_line_magic(source: &str) -> Option<LineMagic<'_>> {
    let trimmed = source.trim();
    if trimmed.is_empty() || trimmed.contains('\n') {
        return None;
    }
    if let Some(cmd) = trimmed.strip_prefix('!') {
        return Some(LineMagic::Bash(cmd.trim_start()));
    }
    let rest = trimmed.strip_prefix('%')?;
    if rest.starts_with('%') {
        return None;
    }
    let (name, tail) = match rest.find(char::is_whitespace) {
        Some(i) => (&rest[..i], rest[i..].trim()),
        None => (rest, ""),
    };
    match name {
        "bash" => Some(LineMagic::Bash(tail)),
        "sh" => Some(LineMagic::Sh(tail)),
        "sql" => {
            // Split leading flags/DSN tokens from the SQL statement if any.
            let mut idx = 0usize;
            let bytes = tail.as_bytes();
            let mut expect_val = false;
            while idx < bytes.len() {
                while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                    idx += 1;
                }
                if idx >= bytes.len() {
                    break;
                }
                let start = idx;
                while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
                    idx += 1;
                }
                let tok = &tail[start..idx];
                if expect_val {
                    expect_val = false;
                    continue;
                }
                if matches!(tok, "--limit" | "-o" | "--out" | "--engine") {
                    expect_val = true;
                    continue;
                }
                if tok.starts_with("--") || tok.starts_with(":connect") || looks_like_dsn(tok) {
                    continue;
                }
                return Some(LineMagic::Sql {
                    args: tail[..start].trim(),
                    query: tail[start..].trim(),
                });
            }
            Some(LineMagic::Sql { args: tail, query: "" })
        }
        _ => None,
    }
}

fn looks_like_dsn(tok: &str) -> bool {
    tok.contains("://")
        || tok == ":memory:"
        || tok.ends_with(".db")
        || tok.ends_with(".sqlite")
        || tok.ends_with(".sqlite3")
        || tok.ends_with(".duckdb")
}

/// Parse flags and positional DSN/alias from a `%%sql` or `%sql` header.
pub fn parse_sql_args(args: &str) -> SqlFlags {
    let mut flags = SqlFlags::default();
    let mut tokens = args.split_whitespace().peekable();
    while let Some(tok) = tokens.next() {
        if tok == "--no-header" {
            flags.no_header = true;
        } else if let Some(val) = tok.strip_prefix("--limit=") {
            flags.limit = val.parse().ok();
        } else if tok == "--limit" {
            if let Some(val) = tokens.next() {
                flags.limit = val.parse().ok();
            }
        } else if tok == "-o" || tok == "--out" {
            if let Some(val) = tokens.next() {
                flags.out_var = Some(val.to_string());
            }
        } else if let Some(val) = tok.strip_prefix("--out=") {
            flags.out_var = Some(val.to_string());
        } else if tok == "--engine" {
            if let Some(val) = tokens.next() {
                flags.engine = match val {
                    "native" => SqlEngine::Native,
                    "python" => SqlEngine::Python,
                    _ => SqlEngine::Auto,
                };
            }
        } else if let Some(val) = tok.strip_prefix("--engine=") {
            flags.engine = match val {
                "native" => SqlEngine::Native,
                "python" => SqlEngine::Python,
                _ => SqlEngine::Auto,
            };
        } else if tok == ":connect" {
            if let Some(val) = tokens.next() {
                flags.connect_cmd = Some(val.to_string());
            }
        } else if !tok.starts_with('-') && flags.dsn.is_none() {
            flags.dsn = Some(tok.to_string());
        }
    }
    flags
}

/// Expand `$VAR` and `${VAR}` references in a DSN using process environment variables.
pub fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'{') {
            chars.next();
            let mut name = String::new();
            for ch in chars.by_ref() {
                if ch == '}' {
                    break;
                }
                name.push(ch);
            }
            out.push_str(&std::env::var(&name).unwrap_or_default());
        } else {
            let mut name = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_ascii_alphanumeric() || ch == '_' {
                    name.push(ch);
                    chars.next();
                } else {
                    break;
                }
            }
            if name.is_empty() {
                out.push('$');
            } else {
                out.push_str(&std::env::var(&name).unwrap_or_default());
            }
        }
    }
    out
}

/// Detect the SQL dialect and normalized target path/URI from `dsn`.
pub fn detect_dialect(dsn: &str) -> (SqlDialect, String) {
    let trimmed = dsn.trim();
    if trimmed.is_empty() || trimmed == ":memory:" {
        return (SqlDialect::Sqlite, ":memory:".to_string());
    }
    if trimmed == "sqlite:///:memory:" || trimmed == "sqlite://:memory:" {
        return (SqlDialect::Sqlite, ":memory:".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("sqlite://") {
        // `sqlite:///abs/path` -> `/abs/path`; `sqlite://rel/path` -> `rel/path`.
        return (SqlDialect::Sqlite, rest.to_string());
    }
    if trimmed == "duckdb:///:memory:" || trimmed == "duckdb://:memory:" {
        return (SqlDialect::DuckDb, ":memory:".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("duckdb://") {
        return (SqlDialect::DuckDb, rest.to_string());
    }
    if trimmed.starts_with("postgres://") || trimmed.starts_with("postgresql://") {
        return (SqlDialect::Postgres, trimmed.to_string());
    }
    if trimmed.starts_with("mysql://") {
        return (SqlDialect::Mysql, trimmed.to_string());
    }
    if trimmed.starts_with("databricks://") {
        return (SqlDialect::Databricks, trimmed.to_string());
    }
    if trimmed.starts_with("snowflake://") {
        return (SqlDialect::Snowflake, trimmed.to_string());
    }
    if trimmed.ends_with(".duckdb") {
        return (SqlDialect::DuckDb, trimmed.to_string());
    }
    (SqlDialect::Sqlite, trimmed.to_string())
}

/// Spawn a native `bash`/`sh` subprocess streaming stdout/stderr into `events_tx`.
pub fn spawn_shell(
    msg_id: String,
    shell: &str,
    script: String,
    cwd: PathBuf,
    events_tx: mpsc::UnboundedSender<Event>,
) -> oneshot::Sender<()> {
    let shell = shell.to_string();
    let (cancel_tx, mut cancel_rx) = oneshot::channel();
    tokio::spawn(async move {
        let child = Command::new(&shell)
            .arg("-c")
            .arg(&script)
            .current_dir(&cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                send_stream(&events_tx, &msg_id, "stderr", format!("{shell}: {e}\n"));
                finish_native(&events_tx, &msg_id);
                return;
            }
        };

        let out_tx = events_tx.clone();
        let out_id = msg_id.clone();
        let out_task = child.stdout.take().map(|stdout| {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    send_stream(&out_tx, &out_id, "stdout", format!("{line}\n"));
                }
            })
        });
        let err_tx = events_tx.clone();
        let err_id = msg_id.clone();
        let err_task = child.stderr.take().map(|stderr| {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    send_stream(&err_tx, &err_id, "stderr", format!("{line}\n"));
                }
            })
        });

        tokio::select! {
            status = child.wait() => {
                if let Some(t) = out_task { let _ = t.await; }
                if let Some(t) = err_task { let _ = t.await; }
                if let Ok(st) = status && !st.success() && let Some(code) = st.code() {
                    send_stream(&events_tx, &msg_id, "stderr", format!("[exit {code}]\n"));
                }
            }
            _ = &mut cancel_rx => {
                let _ = child.kill().await;
                send_stream(&events_tx, &msg_id, "stderr", "Interrupted\n".to_string());
            }
        }
        finish_native(&events_tx, &msg_id);
    });
    cancel_tx
}

/// Spawn a native CLI SQL query (`sqlite3`, `duckdb`, `psql`, `mysql`) emitting `text/csv`.
#[allow(clippy::too_many_arguments)]
pub fn spawn_sql(
    msg_id: String,
    dialect: SqlDialect,
    target: String,
    query: String,
    limit: usize,
    no_header: bool,
    cwd: PathBuf,
    events_tx: mpsc::UnboundedSender<Event>,
) -> oneshot::Sender<()> {
    let (cancel_tx, mut cancel_rx) = oneshot::channel();
    tokio::spawn(async move {
        let mut cmd = build_sql_command(dialect, &target, &query, no_header);
        cmd.current_dir(&cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let bin = dialect_cli_bin(dialect);
                send_stream(
                    &events_tx,
                    &msg_id,
                    "stderr",
                    format!("{bin}: {e} (install `{bin}` or use `--engine python`)\n"),
                );
                finish_native(&events_tx, &msg_id);
                return;
            }
        };

        let wait_fut = child.wait_with_output();
        tokio::select! {
            res = wait_fut => match res {
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
                    if !stderr.trim().is_empty() {
                        send_stream(&events_tx, &msg_id, "stderr", stderr);
                    }
                    let mut stdout = String::from_utf8_lossy(&out.stdout).into_owned();
                    if out.status.success() {
                        if dialect == SqlDialect::Mysql
                            && bin_on_path("mysql")
                            && !stdout.trim().is_empty()
                        {
                            stdout = tsv_to_csv(&stdout);
                        }
                        if stdout.trim().is_empty() {
                            send_stream(&events_tx, &msg_id, "stdout", "ok\n".to_string());
                        } else {
                            let csv_out = cap_csv_rows(&stdout, limit, !no_header);
                            let _ = events_tx.send(Event::Output {
                                parent: msg_id.clone(),
                                output: json!({
                                    "output_type": "execute_result",
                                    "execution_count": serde_json::Value::Null,
                                    "metadata": {},
                                    "data": {
                                        "text/csv": csv_out,
                                        "text/plain": csv_out,
                                    }
                                }),
                            });
                        }
                    }
                }
                Err(e) => send_stream(&events_tx, &msg_id, "stderr", format!("{e}\n")),
            },
            _ = &mut cancel_rx => {
                send_stream(&events_tx, &msg_id, "stderr", "Interrupted\n".to_string());
            }
        }
        finish_native(&events_tx, &msg_id);
    });
    cancel_tx
}

pub fn dialect_cli_bin(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Sqlite => "sqlite3",
        SqlDialect::DuckDb => "duckdb",
        SqlDialect::Postgres => "psql",
        SqlDialect::Mysql => "mysql",
        SqlDialect::Databricks => "dbsqlcli",
        SqlDialect::Snowflake => "snow",
    }
}

fn bin_on_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
}

/// Whether the native CLI binary (or `usql` fallback) for `dialect` is available on `PATH`.
pub fn cli_available(dialect: SqlDialect) -> bool {
    bin_on_path(dialect_cli_bin(dialect)) || bin_on_path("usql")
}

fn build_sql_command(dialect: SqlDialect, target: &str, query: &str, no_header: bool) -> Command {
    if !bin_on_path(dialect_cli_bin(dialect)) && bin_on_path("usql") {
        let mut c = Command::new("usql");
        c.arg(target).arg("--csv");
        if no_header {
            c.arg("-t");
        }
        c.arg("-c").arg(query);
        return c;
    }
    match dialect {
        SqlDialect::Sqlite => {
            let mut c = Command::new("sqlite3");
            c.arg("-csv").arg(if no_header { "-noheader" } else { "-header" }).arg(target).arg(query);
            c
        }
        SqlDialect::DuckDb => {
            let mut c = Command::new("duckdb");
            c.arg("-csv");
            if no_header {
                c.arg("-noheader");
            } else {
                c.arg("-header");
            }
            c.arg(target).arg(query);
            c
        }
        SqlDialect::Postgres => {
            let mut c = Command::new("psql");
            c.arg(target)
                .arg("--csv")
                .arg("-v")
                .arg("ON_ERROR_STOP=1")
                .arg("-c")
                .arg(query);
            if no_header {
                c.arg("-t");
            }
            c
        }
        SqlDialect::Mysql => {
            let mut c = Command::new("mysql");
            c.arg("--batch");
            if no_header {
                c.arg("--skip-column-names");
            }
            apply_mysql_dsn(&mut c, target);
            c.arg("-e").arg(query);
            c
        }
        SqlDialect::Databricks => {
            let mut c = Command::new("dbsqlcli");
            c.arg("--csv").arg("-e").arg(query);
            c
        }
        SqlDialect::Snowflake => {
            let mut c = Command::new("snow");
            c.args(["sql", "--format", "csv", "-q", query]);
            c
        }
    }
}

fn apply_mysql_dsn(cmd: &mut Command, dsn: &str) {
    let rest = dsn.strip_prefix("mysql://").unwrap_or(dsn);
    let (auth_host, db) = rest.split_once('/').unwrap_or((rest, ""));
    let (auth, host_port) = auth_host.rsplit_once('@').unwrap_or(("", auth_host));
    if !auth.is_empty() {
        let (user, pass) = auth.split_once(':').unwrap_or((auth, ""));
        if !user.is_empty() {
            cmd.arg(format!("-u{user}"));
        }
        if !pass.is_empty() {
            cmd.arg(format!("-p{pass}"));
        }
    }
    if !host_port.is_empty() {
        let (host, port) = host_port.split_once(':').unwrap_or((host_port, ""));
        if !host.is_empty() {
            cmd.arg("-h").arg(host);
        }
        if !port.is_empty() {
            cmd.arg("-P").arg(port);
        }
    }
    if !db.is_empty() {
        cmd.arg(db);
    }
}

fn tsv_to_csv(tsv: &str) -> String {
    let mut out = String::with_capacity(tsv.len());
    for line in tsv.lines() {
        for (i, field) in line.split('\t').enumerate() {
            if i > 0 {
                out.push(',');
            }
            if field.contains(',') || field.contains('"') {
                out.push('"');
                out.push_str(&field.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(field);
            }
        }
        out.push('\n');
    }
    out
}

fn cap_csv_rows(csv: &str, limit: usize, has_header: bool) -> String {
    if limit == 0 {
        return csv.to_string();
    }
    let keep = limit + usize::from(has_header);
    let mut lines = csv.lines();
    let mut out = String::new();
    for (i, l) in lines.by_ref().take(keep).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(l);
    }
    out.push('\n');
    out
}

/// Generate a self-contained Python snippet using native Python DB connectors
/// (`sqlite3`, `duckdb`, `psycopg`/`psycopg2`/`sqlalchemy`, `pymysql`) that
/// caches `:memory:` connections, optionally binds `out_var`, and emits `text/csv`.
pub fn python_sql_snippet(
    dialect: SqlDialect,
    target: &str,
    query: &str,
    limit: usize,
    no_header: bool,
    out_var: Option<&str>,
) -> String {
    let d_json = serde_json::to_string(dialect.label()).unwrap_or_else(|_| "\"sqlite\"".into());
    let t_json = serde_json::to_string(target).unwrap_or_else(|_| "\":memory:\"".into());
    let q_json = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".into());
    let assign = out_var
        .filter(|v| !v.is_empty())
        .map(|v| {
            format!(
                "try:\n    import pandas as _pd\n    {v} = _pd.DataFrame(_rows, columns=_cols)\nexcept ImportError:\n    {v} = [dict(zip(_cols, r)) for r in _rows] if _cols else _rows\n"
            )
        })
        .unwrap_or_default();
    let write_header = if no_header { "False" } else { "True" };
    format!(
        r#"def _jotter_run_sql():
    import csv as _csv, io as _io
    from IPython.display import display as _display
    _conns = globals().setdefault("_jotter_sql_conns", {{}})
    _key = ({d_json}, {t_json})
    _conn = _conns.get(_key)
    if _conn is None:
        if {d_json} == "sqlite":
            import sqlite3 as _sq
            _conn = _sq.connect({t_json})
        elif {d_json} == "duckdb":
            import duckdb as _ddb
            _conn = _ddb.connect({t_json})
        elif {d_json} == "postgres":
            try:
                import psycopg as _pg
                _conn = _pg.connect({t_json})
            except ImportError:
                import psycopg2 as _pg
                _conn = _pg.connect({t_json})
        elif {d_json} == "mysql":
            import pymysql as _my
            from urllib.parse import urlparse as _up
            _u = _up({t_json})
            _conn = _my.connect(host=_u.hostname or "localhost", port=_u.port or 3306, user=_u.username, password=_u.password, database=(_u.path or "/").lstrip("/"))
        elif {d_json} == "databricks":
            from databricks import sql as _dbx
            from urllib.parse import urlparse as _up, parse_qs as _qs
            _u = _up({t_json})
            _q = _qs(_u.query)
            _conn = _dbx.connect(
                server_hostname=_u.hostname,
                http_path=(_q.get("http_path") or [_u.path])[0],
                access_token=_u.password or _u.username,
                catalog=(_q.get("catalog") or [None])[0],
                schema=(_q.get("schema") or [None])[0],
            )
        elif {d_json} == "snowflake":
            import snowflake.connector as _sf
            from urllib.parse import urlparse as _up, parse_qs as _qs
            _u = _up({t_json})
            _q = _qs(_u.query)
            _parts = [p for p in (_u.path or "").split("/") if p]
            _conn = _sf.connect(
                account=_u.hostname,
                user=_u.username,
                password=_u.password,
                database=_parts[0] if len(_parts) > 0 else None,
                schema=_parts[1] if len(_parts) > 1 else None,
                warehouse=(_q.get("warehouse") or [None])[0],
                role=(_q.get("role") or [None])[0],
            )
        _conns[_key] = _conn
    _cur = _conn.cursor()
    _cur.execute({q_json})
    _cols = [d[0] for d in _cur.description] if _cur.description else []
    _rows = _cur.fetchmany({limit}) if ({limit} > 0 and _cols) else (_cur.fetchall() if _cols else [])
    if not _cols:
        _conn.commit()
        print("ok")
        return None, None
    _buf = _io.StringIO()
    _w = _csv.writer(_buf)
    if {write_header}:
        _w.writerow(_cols)
    _w.writerows(_rows)
    _csv_txt = _buf.getvalue()
    _display({{"text/csv": _csv_txt, "text/plain": _csv_txt}}, raw=True)
    return _cols, _rows
_cols, _rows = _jotter_run_sql()
{assign}del _jotter_run_sql, _cols, _rows"#
    )
}

fn send_stream(tx: &mpsc::UnboundedSender<Event>, msg_id: &str, name: &str, text: String) {
    let _ = tx.send(Event::Output {
        parent: msg_id.to_string(),
        output: json!({
            "output_type": "stream",
            "name": name,
            "text": text,
        }),
    });
}

fn finish_native(tx: &mpsc::UnboundedSender<Event>, msg_id: &str) {
    let _ = tx.send(Event::Done { parent: msg_id.to_string() });
    let _ = tx.send(Event::Done { parent: msg_id.to_string() });
}

fn sqlparser_dialect(dialect: SqlDialect) -> Box<dyn Dialect> {
    match dialect {
        SqlDialect::Sqlite => Box::new(SQLiteDialect {}),
        SqlDialect::DuckDb => Box::new(DuckDbDialect {}),
        SqlDialect::Postgres => Box::new(PostgreSqlDialect {}),
        SqlDialect::Mysql => Box::new(MySqlDialect {}),
        SqlDialect::Databricks => Box::new(DatabricksDialect {}),
        SqlDialect::Snowflake => Box::new(SnowflakeDialect {}),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SqlParseError {
    /// 0-based line index within `sql_body`.
    pub line: usize,
    pub message: String,
}

/// Parse `sql_body` using `dialect`'s `sqlparser` grammar and return the first syntax error.
pub fn check_sql_syntax(dialect: SqlDialect, sql_body: &str) -> Option<SqlParseError> {
    if sql_body.trim().is_empty() {
        return None;
    }
    let d = sqlparser_dialect(dialect);
    match Parser::parse_sql(d.as_ref(), sql_body) {
        Ok(_) => None,
        Err(e) => {
            let msg = e.to_string();
            let line = extract_sqlparser_line(&msg).unwrap_or(1).saturating_sub(1);
            let clean = msg
                .strip_prefix("sql parser error: ")
                .unwrap_or(&msg)
                .to_string();
            Some(SqlParseError { line, message: clean })
        }
    }
}

fn extract_sqlparser_line(msg: &str) -> Option<usize> {
    let idx = msg.find("at Line: ")?;
    let rest = &msg[idx + "at Line: ".len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlClause {
    TableRef,
    ColumnRef,
    Other,
}

#[derive(Clone, Debug, Default)]
pub struct SqlContext {
    /// Lowercase alias (or table name) -> table name.
    pub aliases: HashMap<String, String>,
    /// Referenced table names in order of appearance.
    pub tables: Vec<String>,
    /// CTE or inline `CREATE TABLE` columns keyed by lowercase name.
    pub local_columns: HashMap<String, Vec<String>>,
    pub clause: Option<SqlClause>,
}

/// Extract referenced tables, aliases (`FROM orders o`), CTE columns, and clause context.
pub fn analyze_sql_context(
    dialect: SqlDialect,
    sql_before_cursor: &str,
    full_sql: &str,
) -> SqlContext {
    let mut ctx = SqlContext::default();
    let d = sqlparser_dialect(dialect);
    if let Ok(stmts) = Parser::parse_sql(d.as_ref(), full_sql) {
        for stmt in &stmts {
            match stmt {
                Statement::Query(q) => {
                    if let Some(with) = &q.with {
                        for cte in &with.cte_tables {
                            let cte_name = cte.alias.name.value.clone();
                            let cols = extract_query_columns(&cte.query);
                            if !cols.is_empty() {
                                ctx.local_columns.insert(cte_name.to_ascii_lowercase(), cols);
                            }
                            if !ctx.tables.iter().any(|t| t.eq_ignore_ascii_case(&cte_name)) {
                                ctx.tables.push(cte_name.clone());
                            }
                            ctx.aliases.insert(cte_name.to_ascii_lowercase(), cte_name);
                        }
                    }
                    if let SetExpr::Select(sel) = q.body.as_ref() {
                        for twj in &sel.from {
                            collect_table_factor(&twj.relation, &mut ctx);
                            for j in &twj.joins {
                                collect_table_factor(&j.relation, &mut ctx);
                            }
                        }
                    }
                }
                Statement::CreateTable(ct) => {
                    let tbl = ct
                        .name
                        .0
                        .last()
                        .and_then(|p| p.as_ident())
                        .map(|id| id.value.clone())
                        .unwrap_or_else(|| ct.name.to_string());
                    let cols: Vec<String> = ct.columns.iter().map(|c| c.name.value.clone()).collect();
                    if !cols.is_empty() {
                        ctx.local_columns.insert(tbl.to_ascii_lowercase(), cols);
                    }
                    if !ctx.tables.iter().any(|t| t.eq_ignore_ascii_case(&tbl)) {
                        ctx.tables.push(tbl);
                    }
                }
                _ => {}
            }
        }
    }
    if ctx.tables.is_empty() {
        // Fallback scan while the query is incomplete mid-typing (e.g. `SELECT o. FROM orders o`).
        scan_from_join_fallback(full_sql, &mut ctx);
    }
    ctx.clause = Some(detect_clause(sql_before_cursor));
    ctx
}

fn extract_query_columns(q: &sqlparser::ast::Query) -> Vec<String> {
    let SetExpr::Select(sel) = q.body.as_ref() else {
        return Vec::new();
    };
    let mut cols = Vec::new();
    for item in &sel.projection {
        match item {
            SelectItem::ExprWithAlias { alias, .. } => cols.push(alias.value.clone()),
            SelectItem::UnnamedExpr(Expr::Identifier(id)) => cols.push(id.value.clone()),
            SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => {
                if let Some(last) = parts.last() {
                    cols.push(last.value.clone());
                }
            }
            _ => {}
        }
    }
    cols
}

fn collect_table_factor(tf: &TableFactor, ctx: &mut SqlContext) {
    if let TableFactor::Table { name, alias, .. } = tf {
        let tbl = name
            .0
            .last()
            .and_then(|p| p.as_ident())
            .map(|id| id.value.clone())
            .unwrap_or_else(|| name.to_string());
        if !ctx.tables.iter().any(|t| t.eq_ignore_ascii_case(&tbl)) {
            ctx.tables.push(tbl.clone());
        }
        ctx.aliases.insert(tbl.to_ascii_lowercase(), tbl.clone());
        if let Some(a) = alias {
            ctx.aliases.insert(a.name.value.to_ascii_lowercase(), tbl);
        }
    }
}

fn scan_from_join_fallback(sql: &str, ctx: &mut SqlContext) {
    let tokens: Vec<&str> = sql
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')'))
        .filter(|t| !t.is_empty())
        .collect();
    let mut i = 0;
    while i + 1 < tokens.len() {
        let kw = tokens[i].to_ascii_uppercase();
        if matches!(kw.as_str(), "FROM" | "JOIN" | "INTO" | "UPDATE") {
            let tbl = tokens[i + 1].trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'));
            if !tbl.is_empty() && !is_clause_keyword(tbl) {
                let tbl_name = tbl.rsplit('.').next().unwrap_or(tbl).to_string();
                if !ctx.tables.iter().any(|t| t.eq_ignore_ascii_case(&tbl_name)) {
                    ctx.tables.push(tbl_name.clone());
                }
                ctx.aliases.insert(tbl_name.to_ascii_lowercase(), tbl_name.clone());
                if i + 2 < tokens.len() {
                    let next = tokens[i + 2];
                    if next.eq_ignore_ascii_case("AS") && i + 3 < tokens.len() {
                        ctx.aliases
                            .insert(tokens[i + 3].to_ascii_lowercase(), tbl_name);
                    } else if !is_clause_keyword(next) {
                        ctx.aliases.insert(next.to_ascii_lowercase(), tbl_name);
                    }
                }
            }
        }
        i += 1;
    }
}

fn is_clause_keyword(tok: &str) -> bool {
    matches!(
        tok.to_ascii_uppercase().as_str(),
        "SELECT" | "FROM" | "WHERE" | "JOIN" | "LEFT" | "RIGHT" | "INNER" | "OUTER" | "CROSS"
            | "ON" | "GROUP" | "ORDER" | "HAVING" | "LIMIT" | "OFFSET" | "UNION" | "SET"
            | "VALUES" | "INTO" | "UPDATE" | "USING"
    )
}

fn detect_clause(sql_before_cursor: &str) -> SqlClause {
    let mut last = SqlClause::Other;
    for raw in sql_before_cursor.split(|c: char| c.is_whitespace() || matches!(c, '(' | ',' | ';')) {
        match raw.to_ascii_uppercase().as_str() {
            "FROM" | "JOIN" | "INTO" | "UPDATE" | "DESCRIBE" => last = SqlClause::TableRef,
            "SELECT" | "WHERE" | "ON" | "HAVING" | "SET" | "BY" => last = SqlClause::ColumnRef,
            _ => {}
        }
    }
    last
}

/// Cached database schema (tables and per-table columns) for SQL completion.
#[derive(Clone, Debug, Default)]
pub struct DbSchema {
    pub tables: Vec<String>,
    /// Lowercase table name -> column names.
    pub columns: HashMap<String, Vec<String>>,
}

/// Whether `query` is a DDL/connection-mutating statement that invalidates `DbSchema`.
pub fn is_ddl_query(query: &str) -> bool {
    let first = query.split_whitespace().next().unwrap_or("");
    matches!(
        first.to_ascii_uppercase().as_str(),
        "CREATE" | "DROP" | "ALTER" | "ATTACH" | "DETACH" | "USE"
    )
}

/// Query `(table, column)` pairs for `dialect` using its native CLI.
pub async fn introspect_schema(dialect: SqlDialect, target: String, cwd: PathBuf) -> DbSchema {
    if target == ":memory:" || !cli_available(dialect) {
        return DbSchema::default();
    }
    let query_buf: String;
    let query = match dialect {
        SqlDialect::Sqlite => {
            "SELECT m.name, p.name FROM sqlite_master m JOIN pragma_table_info(m.name) p \
             WHERE m.type IN ('table','view') AND m.name NOT LIKE 'sqlite_%' \
             ORDER BY m.name, p.cid;"
        }
        SqlDialect::DuckDb => {
            "SELECT table_name, column_name FROM information_schema.columns \
             WHERE table_schema = 'main' ORDER BY table_name, ordinal_position;"
        }
        SqlDialect::Postgres => {
            "SELECT table_name, column_name FROM information_schema.columns \
             WHERE table_schema = 'public' ORDER BY table_name, ordinal_position LIMIT 2000;"
        }
        SqlDialect::Mysql => {
            "SELECT table_name, column_name FROM information_schema.columns \
             WHERE table_schema = DATABASE() ORDER BY table_name, ordinal_position LIMIT 2000;"
        }
        SqlDialect::Databricks | SqlDialect::Snowflake => {
            query_buf = scoped_warehouse_schema_query(dialect, &target);
            &query_buf
        }
    };
    let mut cmd = build_sql_command(dialect, &target, query, true);
    cmd.current_dir(&cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let Ok(out) = cmd.output().await else {
        return DbSchema::default();
    };
    if !out.status.success() {
        return DbSchema::default();
    }
    let mut raw = String::from_utf8_lossy(&out.stdout).into_owned();
    if dialect == SqlDialect::Mysql {
        raw = tsv_to_csv(&raw);
    }
    parse_schema_csv(&raw)
}

fn scoped_warehouse_schema_query(dialect: SqlDialect, dsn: &str) -> String {
    let mut filters = Vec::new();
    let (path_part, query_part) = dsn.split_once('?').unwrap_or((dsn, ""));
    let query_param = |key: &str| -> Option<String> {
        query_part.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k.eq_ignore_ascii_case(key) && !v.is_empty())
                .then(|| v.replace('\'', "''"))
        })
    };
    match dialect {
        SqlDialect::Databricks => {
            if let Some(cat) = query_param("catalog") {
                filters.push(format!("table_catalog = '{cat}'"));
            }
            if let Some(sch) = query_param("schema") {
                filters.push(format!("table_schema = '{sch}'"));
            }
        }
        SqlDialect::Snowflake => {
            let after_host = path_part
                .split_once("://")
                .map(|(_, r)| r.split_once('/').map(|(_, p)| p).unwrap_or(""))
                .unwrap_or("");
            let mut segs = after_host.split('/').filter(|s| !s.is_empty());
            if let Some(db) = segs.next() {
                filters.push(format!("table_catalog = '{}'", db.replace('\'', "''")));
            }
            if let Some(sch) = segs.next() {
                filters.push(format!("table_schema = '{}'", sch.replace('\'', "''")));
            }
        }
        _ => {}
    }
    let where_clause = if filters.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", filters.join(" AND "))
    };
    format!(
        "SELECT table_name, column_name FROM information_schema.columns{where_clause} \
         ORDER BY table_name, ordinal_position LIMIT 2000;"
    )
}

pub fn parse_schema_csv(csv: &str) -> DbSchema {
    let mut schema = DbSchema::default();
    for line in csv.lines() {
        let mut parts = line.splitn(2, ',');
        let Some(tbl) = parts.next().map(|s| s.trim().trim_matches('"')) else { continue };
        let Some(col) = parts.next().map(|s| s.trim().trim_matches('"')) else { continue };
        if tbl.is_empty() || col.is_empty() {
            continue;
        }
        if !schema.tables.iter().any(|t| t.eq_ignore_ascii_case(tbl)) {
            schema.tables.push(tbl.to_string());
        }
        let cols = schema.columns.entry(tbl.to_ascii_lowercase()).or_default();
        if !cols.iter().any(|c| c.eq_ignore_ascii_case(col)) {
            cols.push(col.to_string());
        }
    }
    schema
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cell_and_line_magics() {
        let m = parse_cell_magic("%%sql sqlite:///a.db --limit 10\nSELECT 1;\n").unwrap();
        assert_eq!(m.kind, MagicKind::Sql);
        assert_eq!(m.args, "sqlite:///a.db --limit 10");
        assert_eq!(m.body, "SELECT 1;\n");

        let b = parse_cell_magic("%%bash\necho hi").unwrap();
        assert_eq!(b.kind, MagicKind::Bash);
        assert_eq!(b.body, "echo hi");

        assert_eq!(parse_line_magic("!ls -la"), Some(LineMagic::Bash("ls -la")));
        assert_eq!(parse_line_magic("%sh echo ok"), Some(LineMagic::Sh("echo ok")));
        assert_eq!(
            parse_line_magic("%sql --limit 5 SELECT * FROM t"),
            Some(LineMagic::Sql { args: "--limit 5", query: "SELECT * FROM t" })
        );
        assert_eq!(parse_cell_magic("x = 1"), None);
    }

    #[test]
    fn parses_sql_flags_and_detects_dialects() {
        let flags = parse_sql_args("prod --limit 25 --no-header -o df --engine python");
        assert_eq!(flags.dsn.as_deref(), Some("prod"));
        assert_eq!(flags.limit, Some(25));
        assert!(flags.no_header);
        assert_eq!(flags.out_var.as_deref(), Some("df"));
        assert_eq!(flags.engine, SqlEngine::Python);

        assert_eq!(detect_dialect(""), (SqlDialect::Sqlite, ":memory:".into()));
        assert_eq!(detect_dialect("sqlite:///:memory:"), (SqlDialect::Sqlite, ":memory:".into()));
        assert_eq!(
            detect_dialect("sqlite:///home/kabil/data/sample.db"),
            (SqlDialect::Sqlite, "/home/kabil/data/sample.db".into())
        );
        assert_eq!(detect_dialect("sqlite://a.db"), (SqlDialect::Sqlite, "a.db".into()));
        assert_eq!(detect_dialect("duckdb:///w.duckdb"), (SqlDialect::DuckDb, "/w.duckdb".into()));
        assert_eq!(
            detect_dialect("postgres://u:p@h/db"),
            (SqlDialect::Postgres, "postgres://u:p@h/db".into())
        );
        assert_eq!(
            detect_dialect("mysql://u:p@h/db"),
            (SqlDialect::Mysql, "mysql://u:p@h/db".into())
        );
        assert_eq!(
            detect_dialect("databricks://token:abc@dbc.cloud.databricks.com?http_path=/sql/1.0/warehouses/1"),
            (
                SqlDialect::Databricks,
                "databricks://token:abc@dbc.cloud.databricks.com?http_path=/sql/1.0/warehouses/1".into()
            )
        );
        assert_eq!(
            detect_dialect("snowflake://u:p@acct/db/schema?warehouse=wh"),
            (SqlDialect::Snowflake, "snowflake://u:p@acct/db/schema?warehouse=wh".into())
        );

        unsafe { std::env::set_var("JOTTER_TEST_HOST", "db.local") };
        assert_eq!(expand_env_vars("postgres://$JOTTER_TEST_HOST/app"), "postgres://db.local/app");
        assert_eq!(
            expand_env_vars("postgres://${JOTTER_TEST_HOST}/app"),
            "postgres://db.local/app"
        );
    }

    #[test]
    fn python_sql_snippet_and_csv_helpers() {
        let code = python_sql_snippet(SqlDialect::DuckDb, "w.duckdb", "SELECT 1", 50, false, Some("df"));
        assert!(code.contains("_jotter_sql_conns"));
        assert!(code.contains("duckdb"));
        assert!(code.contains("df = _pd.DataFrame"));
        assert_eq!(tsv_to_csv("a\tb,c\n1\t2\n"), "a,\"b,c\"\n1,2\n");
        assert_eq!(cap_csv_rows("h\n1\n2\n3\n", 2, true), "h\n1\n2\n");
    }

    #[tokio::test]
    async fn native_bash_streams_stdout_and_done() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let _cancel = spawn_shell(
            "m1".into(),
            "sh",
            "echo hello-magic".into(),
            std::env::temp_dir(),
            tx,
        );
        let mut saw_out = false;
        let mut done_count = 0;
        while let Some(ev) = rx.recv().await {
            match ev {
                Event::Output { output, .. } => {
                    if output["text"].as_str().is_some_and(|t| t.contains("hello-magic")) {
                        saw_out = true;
                    }
                }
                Event::Done { .. } => {
                    done_count += 1;
                    if done_count == 2 {
                        break;
                    }
                }
                _ => {}
            }
        }
        assert!(saw_out && done_count == 2);
    }

    #[test]
    fn sqlparser_checks_syntax_across_dialects() {
        assert!(check_sql_syntax(SqlDialect::Postgres, "SELECT 1::int;").is_none());
        assert!(
            check_sql_syntax(SqlDialect::Snowflake, "SELECT id FROM t QUALIFY ROW_NUMBER() OVER (ORDER BY id) = 1;")
                .is_none()
        );
        assert!(
            check_sql_syntax(SqlDialect::Databricks, "SELECT * FROM delta_tbl;").is_none()
        );
        let err = check_sql_syntax(SqlDialect::Sqlite, "SELECT 1\nFROM ;").unwrap();
        assert_eq!(err.line, 1);
    }

    #[test]
    fn sql_context_extracts_aliases_and_clauses() {
        let ctx = analyze_sql_context(
            SqlDialect::Sqlite,
            "SELECT o.",
            "SELECT o. FROM orders o JOIN users u ON o.user_id = u.id",
        );
        assert_eq!(ctx.aliases.get("o").map(String::as_str), Some("orders"));
        assert_eq!(ctx.aliases.get("u").map(String::as_str), Some("users"));
        assert_eq!(ctx.clause, Some(SqlClause::ColumnRef));

        let tbl_ctx = analyze_sql_context(SqlDialect::Sqlite, "SELECT * FROM ", "SELECT * FROM ");
        assert_eq!(tbl_ctx.clause, Some(SqlClause::TableRef));

        let cte_ctx = analyze_sql_context(
            SqlDialect::Snowflake,
            "SELECT a.",
            "WITH active AS (SELECT user_id, amount AS total FROM orders) SELECT a.user_id FROM active a",
        );
        assert_eq!(
            cte_ctx.local_columns.get("active").unwrap(),
            &vec!["user_id".to_string(), "total".to_string()]
        );
        assert_eq!(cte_ctx.aliases.get("a").map(String::as_str), Some("active"));

        let sf_q = scoped_warehouse_schema_query(
            SqlDialect::Snowflake,
            "snowflake://u:p@acct/ANALYTICS/PUBLIC?warehouse=wh",
        );
        assert!(sf_q.contains("table_catalog = 'ANALYTICS'"));
        assert!(sf_q.contains("table_schema = 'PUBLIC'"));
    }

    #[test]
    fn parse_schema_csv_builds_tables_and_columns() {
        let schema = parse_schema_csv("orders,id\norders,amount\nusers,name\n");
        assert_eq!(schema.tables, vec!["orders", "users"]);
        assert_eq!(schema.columns.get("orders").unwrap(), &vec!["id", "amount"]);
        assert!(is_ddl_query("CREATE TABLE foo (id INT);"));
        assert!(!is_ddl_query("SELECT * FROM foo;"));
    }
}
