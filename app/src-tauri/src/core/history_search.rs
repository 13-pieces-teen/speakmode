//! History searches stay inside the DB worker's read snapshot. Cache only
//! one short window of SQLite rowids, never the query or transcript bodies.
use super::*;
use sha2::{Digest, Sha256};

const WINDOW: usize = 256;
const PAGE_LIMIT: u64 = 50;

#[derive(PartialEq)]
struct SearchKey {
    query_hash: [u8; 32],
    local_changes: u64,
    data_version: i64,
}

pub(super) struct SearchWindow {
    key: SearchKey,
    start: u64,
    rowids: Vec<i64>,
    total: u64,
}

impl SearchWindow {
    fn page(&self, cursor: u64, limit: u64) -> Option<&[i64]> {
        if cursor >= self.total {
            return Some(&[]);
        }
        let start = usize::try_from(cursor.checked_sub(self.start)?).ok()?;
        let count = limit.min(self.total - cursor) as usize;
        self.rowids.get(start..start.checked_add(count)?)
    }
}

impl Store {
    pub fn filtered_history(
        &self, query: &str, cursor: u64, limit: u64, filter: &HistoryFilter,
    ) -> StoreResult<HistoryPage> {
        if filter.from_date.is_none() && filter.through_date.is_none() && filter.mode_id.is_none() {
            return self.history_list(query, cursor, limit);
        }
        if query.chars().nth(4000).is_some()
            || matches!((filter.from_date, filter.through_date), (Some(a), Some(b)) if a > b)
            || filter.mode_id.as_ref().is_some_and(|id| id.is_empty() || id.len() > 1024)
        {
            return Err(invalid("invalid history filter"));
        }
        let offset = i64_checked(cursor)?;
        let limit = limit.clamp(1, PAGE_LIMIT);
        let query = folded(query.trim());
        let from = filter.from_date.map(|date| date.to_string());
        let through = filter.through_date.map(|date| date.to_string());
        // Use the frozen local day and the current revision's mode, even after
        // travelling, renaming a mode or adopting a different rewrite.
        const MATCHING: &str = "
            FROM sessions s
            WHERE (?1='' OR instr(s.search_text,?1)>0)
              AND (?2 IS NULL OR json_extract(s.seed,'$.endLocalDate') >= ?2)
              AND (?3 IS NULL OR json_extract(s.seed,'$.endLocalDate') <= ?3)
              AND (?4 IS NULL OR ?4 = CASE WHEN s.output_id IS NULL
                   THEN json_extract(s.seed,'$.modeSnapshot.modeId')
                   ELSE (SELECT json_extract(o.data,'$.modeSnapshot.modeId') FROM outputs o
                         WHERE o.id=s.output_id AND o.session_id=s.id) END)";
        let read = |store: &Store| {
            let total = store.connection.prepare_cached(&format!("SELECT COUNT(*) {MATCHING}"))?
                .query_row(params![query, from, through, filter.mode_id], |row| row.get::<_, u64>(0))?;
            let mut page = store.connection.prepare_cached(&format!(
                "SELECT s.rowid {MATCHING} ORDER BY s.ended_at DESC,s.id DESC LIMIT ?5 OFFSET ?6"
            ))?;
            let ids = page.query_map(params![query, from, through, filter.mode_id, limit, offset], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<i64>>>()?;
            let items = store.history_summaries(&ids)?;
            let next = cursor.saturating_add(items.len() as u64);
            Ok(HistoryPage { items, total, next_cursor: (next < total).then_some(next) })
        };
        if self.connection.is_autocommit() { self.read_consistent(read) } else { read(self) }
    }

    pub fn history_list(&self, query: &str, cursor: u64, limit: u64) -> StoreResult<HistoryPage> {
        if query.chars().nth(4000).is_some() {
            return Err(invalid("search query is too long"));
        }
        let cursor_sql = i64_checked(cursor)?;
        let limit = limit.clamp(1, PAGE_LIMIT);
        let query = folded(query.trim());
        let read = |store: &Store| {
            let (items, total) = if query.is_empty() {
                store.history_search.take();
                store.recent_history(cursor_sql, limit)?
            } else {
                store.search_history(&query, cursor, limit)?
            };
            let next = cursor.saturating_add(items.len() as u64);
            Ok(HistoryPage { items, total, next_cursor: (next < total).then_some(next) })
        };
        // The worker already opened a transaction. Direct Store calls need
        // the same guarantee between the version check, scan and page read.
        if self.connection.is_autocommit() {
            self.read_consistent(read)
        } else {
            read(self)
        }
    }

    fn recent_history(&self, cursor: i64, limit: u64) -> StoreResult<(Vec<HistorySummary>, u64)> {
        let total = self.connection.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
        // Seek via the covering index before joining large JSON records.
        let mut stmt = self.connection.prepare_cached(&format!(
            "{HISTORY_SELECT}
             WHERE (s.ended_at,s.id) <= (
                 SELECT ended_at,id FROM sessions ORDER BY ended_at DESC,id DESC LIMIT 1 OFFSET ?1
             )
             ORDER BY s.ended_at DESC,s.id DESC LIMIT ?2"
        ))?;
        let mut rows = stmt.query(params![cursor, limit])?;
        let mut items = Vec::with_capacity(limit as usize);
        while let Some(row) = rows.next()? {
            items.push(summary(&history_detail(row)?));
        }
        Ok((items, total))
    }

    fn search_history(
        &self, query: &str, cursor: u64, limit: u64,
    ) -> StoreResult<(Vec<HistorySummary>, u64)> {
        // total_changes covers our own writes. data_version catches commits
        // by other connections, including deletion and SQLite rowid reuse.
        let key = SearchKey {
            query_hash: Sha256::digest(query.as_bytes()).into(),
            local_changes: self.connection.total_changes(),
            data_version: self.connection.query_row("PRAGMA main.data_version", [], |r| r.get(0))?,
        };
        let read_only = self.connection.transaction_state(None)? == rusqlite::TransactionState::Read;
        let cache = self.history_search.take().filter(|window| read_only && window.key == key);
        let window = match cache {
            Some(hit) if hit.page(cursor, limit).is_some() => hit,
            other => self.scan_history(query, key, cursor, other.map(|prior| prior.total))?,
        };
        let ids = window.page(cursor, limit).ok_or(StoreError::NotFound)?;
        let items = self.history_summaries(ids)?;
        let total = window.total;
        if read_only {
            self.history_search.replace(Some(window));
        }
        Ok((items, total))
    }

    fn scan_history(
        &self, query: &str, key: SearchKey, start: u64, known_total: Option<u64>,
    ) -> StoreResult<SearchWindow> {
        let mut stmt = self.connection.prepare_cached(
            "SELECT rowid FROM sessions WHERE instr(search_text,?1)>0
             ORDER BY ended_at DESC,id DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rowids = stmt.query_map(params![query, WINDOW, start], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        // A dense first window makes a sequential count cheaper than
        // fetching the entire remaining table through the sort index.
        // Treat SQLite's step counter only as a cost hint, never as a count.
        let steps = stmt.reset_status(rusqlite::StatementStatus::FullscanStep);
        let dense = rowids.len() == WINDOW && (0..(2 * WINDOW) as i32).contains(&steps);
        let total = match known_total {
            Some(total) => total,
            // A direct jump past the end also needs an independent count
            // because OFFSET does not report how many rows it skipped.
            None if dense || (start > 0 && rowids.is_empty()) => self.connection.query_row(
                "SELECT COUNT(*) FROM sessions WHERE instr(search_text,?1)>0",
                [query], |r| r.get(0),
            )?,
            None if rowids.len() == WINDOW => {
                // The remainder starts strictly after the window's last hit.
                // Never load an unbounded list of IDs to get an exact count.
                let remaining: u64 = self.connection.query_row(
                    "SELECT COUNT(*) FROM sessions
                     WHERE (ended_at,id) < (SELECT ended_at,id FROM sessions WHERE rowid=?2)
                     AND instr(search_text,?1)>0",
                    params![query, rowids[WINDOW - 1]], |r| r.get(0),
                )?;
                start + WINDOW as u64 + remaining
            }
            None => start + rowids.len() as u64,
        };
        Ok(SearchWindow { key, start, rowids, total })
    }

    fn history_summaries(&self, ids: &[i64]) -> StoreResult<Vec<HistorySummary>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // Keep sorting in terms of rowids. SQL ORDER BY after the joins can
        // push complete transcript bodies into a temporary sort table.
        let mut stmt = self.connection.prepare_cached(&format!(
            "{HISTORY_SELECT} WHERE s.rowid IN (SELECT value FROM json_each(?1))"
        ))?;
        let mut rows = stmt.query([serde_json::to_string(ids)?])?;
        let mut found = HashMap::with_capacity(ids.len());
        while let Some(row) = rows.next()? {
            found.insert(row.get::<_, i64>(8)?, summary(&history_detail(row)?));
        }
        ids.iter().map(|id| found.remove(id).ok_or(StoreError::NotFound)).collect()
    }
}

// Previous count + joined OFFSET implementation for differential tests only.
#[cfg(test)]
impl Store {
    pub(crate) fn history_list_baseline(&self, query: &str, cursor: u64, limit: u64) -> StoreResult<HistoryPage> {
        if query.chars().nth(4000).is_some() { return Err(invalid("search query is too long")); }
        let query = folded(query.trim());
        let limit = limit.clamp(1, 50);
        let total: u64 = if query.is_empty() {
            self.connection.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?
        } else {
            self.connection.query_row("SELECT COUNT(*) FROM sessions WHERE instr(search_text,?1)>0", [&query], |r| r.get(0))?
        };
        let mut stmt = self.connection.prepare_cached(&format!(
            "{HISTORY_SELECT} WHERE ?1='' OR instr(s.search_text,?1)>0
             ORDER BY s.ended_at DESC, s.id DESC LIMIT ?2 OFFSET ?3"
        ))?;
        let mut rows = stmt.query(params![query, i64_checked(limit)?, i64_checked(cursor)?])?;
        let mut items = Vec::with_capacity(limit as usize);
        while let Some(row) = rows.next()? {
            items.push(summary(&history_detail(row)?));
        }
        let next = cursor.saturating_add(items.len() as u64);
        Ok(HistoryPage { items, total, next_cursor: (next < total).then_some(next) })
    }
}
