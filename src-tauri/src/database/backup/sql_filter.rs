use crate::error::AppError;

use super::{CC_SWITCH_SQL_EXPORT_HEADER, CONFIG_SQL_EXPORT_HEADER, USAGE_TABLES};

fn invalid() -> AppError {
    AppError::InvalidInput("无法安全过滤此 SQL 文件，请使用 CC Switch 导出的备份".into())
}

#[derive(Debug)]
struct Token<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// Split at top-level semicolons without splitting quoted literals, so a large
/// backup is handled statement by statement instead of one giant token list.
fn split_statements(body: &str) -> Result<Vec<&str>, AppError> {
    let bytes = body.as_bytes();
    let mut statements = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' => {
                let quote = bytes[i];
                i += 1;
                loop {
                    let Some(byte) = bytes.get(i) else {
                        return Err(invalid());
                    };
                    if *byte == quote {
                        if bytes.get(i + 1) == Some(&quote) {
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
            }
            b';' => {
                let statement = body[start..i].trim();
                if !statement.is_empty() {
                    statements.push(statement);
                }
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    if !body[start..].trim().is_empty() {
        return Err(invalid());
    }
    Ok(statements)
}

fn tokens(sql: &str) -> Result<Vec<Token<'_>>, AppError> {
    let bytes = sql.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if bytes[i] == b'\'' || bytes[i] == b'"' {
            let quote = bytes[i];
            i += 1;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == quote {
                    i += 1;
                    if i < bytes.len() && bytes[i] == quote {
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            if !closed {
                return Err(invalid());
            }
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
        } else if bytes[i].is_ascii_digit() || matches!(bytes[i], b'-' | b'+') {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'+' | b'-'))
            {
                i += 1;
            }
        } else if matches!(bytes[i], b'(' | b')' | b',' | b'=') {
            i += 1;
        } else {
            return Err(invalid());
        }
        result.push(Token {
            text: &sql[start..i],
            start,
            end: i,
        });
    }
    Ok(result)
}

fn identifier(s: &str) -> Option<String> {
    if let Some(inner) = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(inner.replace("\"\"", "\""))
    } else if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Some(s.to_string())
    } else {
        None
    }
}

fn quoted(s: &str) -> Option<String> {
    s.strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .map(|s| s.replace("''", "'"))
}

fn value(ts: &[Token<'_>], i: &mut usize) -> Result<(), AppError> {
    let s = ts.get(*i).ok_or_else(invalid)?.text;
    if s.eq_ignore_ascii_case("CAST") {
        let next = ts.get(*i..*i + 6).ok_or_else(invalid)?;
        if next[1].text != "("
            || !next[2].text.eq_ignore_ascii_case("X")
            || quoted(next[3].text).is_none()
            || !next[4].text.eq_ignore_ascii_case("AS")
            || !next[5].text.eq_ignore_ascii_case("TEXT")
            || ts.get(*i + 6).map(|t| t.text) != Some(")")
        {
            return Err(invalid());
        }
        *i += 7;
    } else if s.eq_ignore_ascii_case("X") {
        if quoted(ts.get(*i + 1).ok_or_else(invalid)?.text).is_none() {
            return Err(invalid());
        }
        *i += 2;
    } else if quoted(s).is_some() || s.eq_ignore_ascii_case("NULL") || s.parse::<f64>().is_ok() {
        *i += 1;
    } else {
        return Err(invalid());
    }
    Ok(())
}

fn is_usage_table(name: &str) -> bool {
    USAGE_TABLES.iter().any(|t| t.eq_ignore_ascii_case(name))
}

fn filter_insert(statement: &str, ts: &[Token<'_>]) -> Result<Option<String>, AppError> {
    if ts.len() < 7 || !ts[1].text.eq_ignore_ascii_case("INTO") {
        return Err(invalid());
    }
    let table = identifier(ts[2].text).ok_or_else(invalid)?;
    let mut i = 3;
    let mut columns = Vec::new();
    if ts.get(i).map(|t| t.text) == Some("(") {
        i += 1;
        loop {
            columns.push(identifier(ts.get(i).ok_or_else(invalid)?.text).ok_or_else(invalid)?);
            i += 1;
            match ts.get(i).map(|t| t.text) {
                Some(",") => i += 1,
                Some(")") => {
                    i += 1;
                    break;
                }
                _ => return Err(invalid()),
            }
        }
    }
    if !ts
        .get(i)
        .is_some_and(|t| t.text.eq_ignore_ascii_case("VALUES"))
    {
        return Err(invalid());
    }
    let prefix_end = ts[i].end;
    i += 1;
    let mut rows = Vec::new();
    loop {
        let begin = ts.get(i).ok_or_else(invalid)?.start;
        if ts[i].text != "(" {
            return Err(invalid());
        }
        i += 1;
        let first = ts.get(i).ok_or_else(invalid)?.text;
        let mut count = 0;
        loop {
            value(ts, &mut i)?;
            count += 1;
            match ts.get(i).map(|t| t.text) {
                Some(",") => i += 1,
                Some(")") => break,
                _ => return Err(invalid()),
            }
        }
        let end = ts[i].end;
        i += 1;
        if !columns.is_empty() && count != columns.len() {
            return Err(invalid());
        }
        if table.eq_ignore_ascii_case("sqlite_sequence") {
            if count != 2
                || (!columns.is_empty()
                    && (columns.len() != 2
                        || !columns[0].eq_ignore_ascii_case("name")
                        || !columns[1].eq_ignore_ascii_case("seq")))
            {
                return Err(invalid());
            }
            let name = quoted(first).ok_or_else(invalid)?;
            if !is_usage_table(&name) {
                rows.push(&statement[begin..end]);
            }
        } else if !is_usage_table(&table) {
            rows.push(&statement[begin..end]);
        }
        match ts.get(i) {
            Some(token) if token.text == "," => i += 1,
            None => break,
            _ => return Err(invalid()),
        }
    }
    if rows.is_empty() {
        Ok(None)
    } else {
        Ok(Some(format!(
            "{} {};\n",
            &statement[..prefix_end],
            rows.join(",")
        )))
    }
}

struct Builder {
    output: String,
    began: bool,
    committed: bool,
    tables: Vec<String>,
}

impl Builder {
    fn apply(&mut self, stmt: &str) -> Result<(), AppError> {
        let local = tokens(stmt)?;
        if local.is_empty() {
            return Err(invalid());
        }
        let first = local[0].text;
        if first.eq_ignore_ascii_case("PRAGMA") {
            if local.len() != 4
                || local[2].text != "="
                || !["foreign_keys", "user_version"]
                    .iter()
                    .any(|p| local[1].text.eq_ignore_ascii_case(p))
                || !(local[3].text.eq_ignore_ascii_case("ON")
                    || local[3].text.eq_ignore_ascii_case("OFF")
                    || local[3].text.parse::<u32>().is_ok())
            {
                return Err(invalid());
            }
            self.output.push_str(stmt);
            self.output.push_str(";\n");
        } else if first.eq_ignore_ascii_case("BEGIN") {
            if self.began
                || self.committed
                || local.len() != 2
                || !local[1].text.eq_ignore_ascii_case("TRANSACTION")
            {
                return Err(invalid());
            }
            self.began = true;
            self.output.push_str(stmt);
            self.output.push_str(";\n");
        } else if first.eq_ignore_ascii_case("COMMIT") {
            if !self.began || self.committed || local.len() != 1 {
                return Err(invalid());
            }
            self.committed = true;
            self.output.push_str(stmt);
            self.output.push_str(";\n");
        } else if first.eq_ignore_ascii_case("CREATE") {
            if !self.began || self.committed {
                return Err(invalid());
            }
            let is_table = local
                .get(1)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("TABLE"));
            let is_index = local
                .get(1)
                .is_some_and(|t| t.text.eq_ignore_ascii_case("INDEX"))
                || (local
                    .get(1)
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("UNIQUE"))
                    && local
                        .get(2)
                        .is_some_and(|t| t.text.eq_ignore_ascii_case("INDEX")));
            if !is_table && !is_index {
                return Err(invalid());
            }
            if is_table {
                let idx = if local
                    .get(2)
                    .is_some_and(|t| t.text.eq_ignore_ascii_case("IF"))
                {
                    5
                } else {
                    2
                };
                self.tables.push(
                    identifier(local.get(idx).ok_or_else(invalid)?.text).ok_or_else(invalid)?,
                );
            }
            self.output.push_str(stmt);
            self.output.push_str(";\n");
        } else if first.eq_ignore_ascii_case("INSERT") {
            if !self.began || self.committed {
                return Err(invalid());
            }
            if let Some(filtered) = filter_insert(stmt, &local)? {
                self.output.push_str(&filtered);
            }
        } else if first.eq_ignore_ascii_case("DELETE") {
            if !self.began
                || self.committed
                || local.len() != 3
                || !local[1].text.eq_ignore_ascii_case("FROM")
                || !local[2].text.eq_ignore_ascii_case("sqlite_sequence")
            {
                return Err(invalid());
            }
            self.output.push_str(stmt);
            self.output.push_str(";\n");
        } else {
            return Err(invalid());
        }
        Ok(())
    }
}

pub(super) fn filter(sql: &str) -> Result<String, AppError> {
    let sql = sql.trim_start_matches('\u{feff}').trim_start();
    let rest = if let Some(rest) = sql.strip_prefix(CC_SWITCH_SQL_EXPORT_HEADER) {
        rest
    } else if let Some(rest) = sql.strip_prefix(CONFIG_SQL_EXPORT_HEADER) {
        rest
    } else {
        return Err(invalid());
    };
    let mut body = rest;
    while body.trim_start().starts_with("--") {
        body = body.trim_start().split_once('\n').ok_or_else(invalid)?.1;
    }
    let mut builder = Builder {
        output: format!("{CONFIG_SQL_EXPORT_HEADER}\n"),
        began: false,
        committed: false,
        tables: Vec::new(),
    };
    for stmt in split_statements(body)? {
        builder.apply(stmt)?;
    }
    let missing = [
        "providers",
        "provider_endpoints",
        "mcp_servers",
        "prompts",
        "skills",
        "skill_repos",
        "settings",
    ]
    .into_iter()
    .filter(|t| !builder.tables.iter().any(|v| v.eq_ignore_ascii_case(t)))
    .collect::<Vec<_>>();
    if !builder.began || !builder.committed || !missing.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "无法安全过滤此 SQL 文件（{}），请使用 CC Switch 导出的备份",
            if !missing.is_empty() {
                format!("缺少配置表 {}", missing.join(", "))
            } else {
                "事务不完整".to_string()
            }
        )));
    }
    Ok(builder.output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_generated_export_statement_filters_cleanly() {
        let db = crate::database::Database::memory().unwrap();
        let sql = db.export_sql_string().unwrap();
        let body = sql
            .trim_start_matches(super::CONFIG_SQL_EXPORT_HEADER)
            .trim_start();
        let mut body = body;
        while body.trim_start().starts_with("--") {
            body = body.trim_start().split_once('\n').unwrap().1;
        }
        for stmt in split_statements(body).unwrap() {
            let snippet: String = stmt.chars().take(120).collect();
            tokens(stmt).unwrap_or_else(|e| panic!("statement failed to tokenize: {snippet}\n{e}"));
        }
        let filtered = filter(&sql).unwrap();
        assert!(!filtered.contains("INSERT INTO \"proxy_request_logs\""));
    }
}
