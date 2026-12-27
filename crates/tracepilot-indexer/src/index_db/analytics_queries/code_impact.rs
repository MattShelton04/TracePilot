use std::collections::{HashMap, HashSet};

use crate::Result;
use rusqlite::{Connection, params_from_iter};

use tracepilot_core::analytics::types::*;
use tracepilot_core::provider::SessionSource;

use super::super::helpers::*;

/// A modified file's path in one spelling, so a file that tools and sessions
/// spell differently counts once. Matches the frontend's `filePathKey`
/// (`apps/desktop/src/utils/metricsView.ts`), which Overview, Metrics and
/// Compare count by:
/// - a Windows drive letter is upper-cased (`c:\w` is `C:/w`);
/// - every run of `/` and `\` becomes one `/`, including a leading `\\server`
///   or `//server`, which becomes `/server`.
fn file_path_key(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let bytes = path.as_bytes();
    let mut chars = path.chars();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
        && let Some(first) = chars.next()
    {
        out.push(first.to_ascii_uppercase());
    }
    let mut prev_slash = false;
    for ch in chars {
        if ch == '/' || ch == '\\' {
            if !prev_slash {
                out.push('/');
                prev_slash = true;
            }
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    out
}

struct FileAggregate {
    file_id: u32,
    max_raw_path: String,
    sessions: HashSet<u32>,
}

pub(super) fn query_code_impact(
    conn: &Connection,
    from_date: Option<&str>,
    to_date: Option<&str>,
    repo: Option<&str>,
    hide_empty: bool,
    source: Option<SessionSource>,
) -> Result<CodeImpactData> {
    let repo = RepositoryScope::resolve(conn, repo.as_slice(), false)?;
    let (mut where_clause, mut bind_values) =
        build_date_repo_filter(from_date, to_date, repo.as_ref(), hide_empty);
    append_source_filter(&mut where_clause, &mut bind_values, source);

    // Aggregate lines overall and by day in one scan of `sessions`. Grouping
    // without `AND d IS NOT NULL` includes untimestamped sessions in the
    // overall totals while omitting the NULL bucket from `changes_by_day`.
    let cbd_sql = format!(
        "SELECT date(COALESCE(s.updated_at, s.created_at)) AS d,
                COALESCE(SUM(s.lines_added), 0), COALESCE(SUM(s.lines_removed), 0)
         FROM sessions s{where_clause}
         GROUP BY d ORDER BY d"
    );
    let refs = to_refs(&bind_values);
    let mut cbd_stmt = conn.prepare(&cbd_sql)?;
    let cbd_rows = cbd_stmt.query_map(params_from_iter(refs.iter().copied()), |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut total_added: i64 = 0;
    let mut total_removed: i64 = 0;
    let mut changes_by_day: Vec<DayChanges> = Vec::new();
    for row in cbd_rows {
        let (date, additions, deletions) = row?;
        total_added += additions;
        total_removed += deletions;
        if let Some(date) = date {
            changes_by_day.push(DayChanges {
                date,
                additions: additions.max(0) as u64,
                deletions: deletions.max(0) as u64,
            });
        }
    }

    // One scan of `session_modified_files` computes file-type breakdown,
    // top-20 most modified files, and total distinct files together.
    let files_sql = format!(
        "SELECT f.session_id, f.file_path, f.extension
         FROM session_modified_files f
         JOIN sessions s ON s.id = f.session_id{where_clause}"
    );
    let refs = to_refs(&bind_values);
    let mut files_stmt = conn.prepare(&files_sql)?;
    let mut rows = files_stmt.query(params_from_iter(refs.iter().copied()))?;

    let mut session_ids: HashMap<String, u32> = HashMap::new();
    let mut files_by_key: HashMap<String, FileAggregate> = HashMap::new();
    let mut ext_pairs: HashMap<String, HashSet<(u32, u32)>> = HashMap::new();
    let mut last_sid = String::new();
    let mut last_sid_id: u32 = 0;

    while let Some(row) = rows.next()? {
        let sid_str = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
        let sid_id = if !last_sid.is_empty() && sid_str == last_sid.as_str() {
            last_sid_id
        } else {
            last_sid.clear();
            last_sid.push_str(sid_str);
            let next_id = session_ids.len() as u32;
            let id = *session_ids.entry(sid_str.to_owned()).or_insert(next_id);
            last_sid_id = id;
            id
        };

        let raw_path = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
        let key = file_path_key(raw_path);
        let next_file_id = files_by_key.len() as u32;
        let file_id = match files_by_key.get_mut(&key) {
            Some(entry) => {
                if raw_path > entry.max_raw_path.as_str() {
                    entry.max_raw_path.clear();
                    entry.max_raw_path.push_str(raw_path);
                }
                entry.sessions.insert(sid_id);
                entry.file_id
            }
            None => {
                let mut sessions = HashSet::with_capacity(2);
                sessions.insert(sid_id);
                files_by_key.insert(
                    key,
                    FileAggregate {
                        file_id: next_file_id,
                        max_raw_path: raw_path.to_owned(),
                        sessions,
                    },
                );
                next_file_id
            }
        };

        // Extensions group case-insensitively (`.MD` with `.md`) under the
        // lowercase label, matching `COALESCE(LOWER(f.extension), '(no ext)')`.
        let ext = match row.get_ref(2)? {
            rusqlite::types::ValueRef::Null => "(no ext)".to_owned(),
            other => other
                .as_str()
                .map_err(rusqlite::Error::from)?
                .to_ascii_lowercase(),
        };
        ext_pairs.entry(ext).or_default().insert((sid_id, file_id));
    }

    let files_modified = files_by_key.len() as u32;

    let mut file_type_entries: Vec<(String, u32)> = ext_pairs
        .into_iter()
        .map(|(ext, pairs)| (ext, pairs.len() as u32))
        .collect();
    file_type_entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    let total_ext_count: u32 = file_type_entries.iter().map(|(_, count)| *count).sum();
    let file_type_breakdown: Vec<FileTypeEntry> = file_type_entries
        .into_iter()
        .map(|(extension, count)| {
            let percentage = if total_ext_count > 0 {
                (count as f64 / total_ext_count as f64) * 100.0
            } else {
                0.0
            };
            FileTypeEntry {
                extension,
                count,
                percentage,
            }
        })
        .collect();

    let mut ranked_files: Vec<(String, String, u64)> = files_by_key
        .into_iter()
        .map(|(key, agg)| (key, agg.max_raw_path, agg.sessions.len() as u64))
        .collect();
    ranked_files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    ranked_files.truncate(20);
    let most_modified_files: Vec<ModifiedFileEntry> = ranked_files
        .into_iter()
        .map(|(_, path, count)| ModifiedFileEntry {
            path,
            additions: count,
            deletions: 0,
        })
        .collect();

    let net_change = total_added - total_removed;

    Ok(CodeImpactData {
        files_modified,
        lines_added: total_added.max(0) as u64,
        lines_removed: total_removed.max(0) as u64,
        net_change,
        file_type_breakdown,
        most_modified_files,
        changes_by_day,
    })
}
