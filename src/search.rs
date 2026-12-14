use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Result;

use crate::index::SessionIndex;
use crate::model::Session;

type GenerationKey = Vec<Vec<(tantivy::index::SegmentId, u32)>>;

struct CachedCounts {
    gen_key: GenerationKey,
    total: usize,
    by_agent: HashMap<String, usize>,
}

#[derive(Clone)]
pub struct SearchEngine {
    index: SessionIndex,
    extras: Vec<(String, SessionIndex)>,
    counts_cache: Arc<Mutex<Option<CachedCounts>>>,
}

fn prefer_session(candidate: &Session, current: &Session) -> bool {
    (candidate.timestamp, !candidate.origin.is_empty())
        > (current.timestamp, !current.origin.is_empty())
}

impl SearchEngine {
    pub fn open_default() -> Result<Self> {
        Ok(Self {
            index: SessionIndex::open_default()?,
            extras: Vec::new(),
            counts_cache: Arc::new(Mutex::new(None)),
        })
    }

    pub fn open_with_extras(extra_paths: &[(String, PathBuf)]) -> Result<Self> {
        let index = SessionIndex::open_default()?;
        let extras = extra_paths
            .iter()
            .filter_map(|(origin, path)| {
                SessionIndex::open(path.clone())
                    .ok()
                    .map(|idx| (origin.clone(), idx))
            })
            .collect();
        Ok(Self {
            index,
            extras,
            counts_cache: Arc::new(Mutex::new(None)),
        })
    }

    #[allow(dead_code)]
    pub fn from_index(index: SessionIndex) -> Self {
        Self {
            index,
            extras: Vec::new(),
            counts_cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn from_index_with_extras(index: SessionIndex, extras: Vec<(String, SessionIndex)>) -> Self {
        Self {
            index,
            extras,
            counts_cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn reload(&mut self) -> Result<()> {
        self.index.reload()?;
        for (_, extra) in &mut self.extras {
            let _ = extra.reload();
        }
        if let Ok(mut guard) = self.counts_cache.lock() {
            *guard = None;
        }
        Ok(())
    }

    /// Compute and cache deduped `(total, by_agent)` counts from columnar fast
    /// fields (`known_sessions`), keyed by the exact Tantivy `(SegmentId, num_docs)`
    /// generation across local and extra indexes so per-frame TUI renders never
    /// decompress stored conversation content and never serve stale counts.
    fn cached_counts(&self) -> (usize, HashMap<String, usize>) {
        let mut gen_key = Vec::with_capacity(1 + self.extras.len());
        gen_key.push(self.index.generation_key().unwrap_or_default());
        for (_, idx) in &self.extras {
            gen_key.push(idx.generation_key().unwrap_or_default());
        }
        if let Ok(guard) = self.counts_cache.lock()
            && let Some(cached) = guard.as_ref()
            && cached.gen_key == gen_key
        {
            return (cached.total, cached.by_agent.clone());
        }
        let mut seen: HashSet<(String, String)> = HashSet::new();
        if let Ok(known) = self.index.known_sessions() {
            seen.extend(known.into_keys());
        }
        for (_, idx) in &self.extras {
            if let Ok(known) = idx.known_sessions() {
                seen.extend(known.into_keys());
            }
        }
        let total = seen.len();
        let mut by_agent: HashMap<String, usize> = HashMap::new();
        for (agent, _) in seen {
            *by_agent.entry(agent).or_insert(0) += 1;
        }
        if let Ok(mut guard) = self.counts_cache.lock() {
            *guard = Some(CachedCounts {
                gen_key,
                total,
                by_agent: by_agent.clone(),
            });
        }
        (total, by_agent)
    }

    pub fn all_sessions(&self) -> Vec<Session> {
        if self.extras.is_empty() {
            return self.index.all_sessions().unwrap_or_default();
        }
        let mut merged: HashMap<(String, String), Session> = HashMap::new();
        for s in self.index.all_sessions().unwrap_or_default() {
            let key = (s.agent.clone(), s.id.clone());
            merged
                .entry(key)
                .and_modify(|cur| {
                    if prefer_session(&s, cur) {
                        *cur = s.clone();
                    }
                })
                .or_insert(s);
        }
        for (origin, idx) in &self.extras {
            for mut s in idx.all_sessions().unwrap_or_default() {
                s.origin = origin.clone();
                let key = (s.agent.clone(), s.id.clone());
                merged
                    .entry(key)
                    .and_modify(|cur| {
                        if prefer_session(&s, cur) {
                            *cur = s.clone();
                        }
                    })
                    .or_insert(s);
            }
        }
        let mut sessions: Vec<Session> = merged.into_values().collect();
        sessions.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        sessions
    }

    pub fn total_len(&self) -> usize {
        if self.extras.is_empty() {
            return self.index.total_len().unwrap_or(0);
        }
        self.cached_counts().0
    }

    pub fn count_result(
        &self,
        query: &str,
        agent_filter: Option<&str>,
        directory_filter: Option<&str>,
    ) -> Result<usize> {
        if self.extras.is_empty() {
            return self
                .index
                .search_count(query, agent_filter, directory_filter);
        }
        let mut keys: HashSet<(String, String)> = self
            .index
            .matching_session_keys(query, agent_filter, directory_filter)?
            .into_iter()
            .collect();
        for (_, idx) in &self.extras {
            if let Ok(extra_keys) =
                idx.matching_session_keys(query, agent_filter, directory_filter)
            {
                keys.extend(extra_keys);
            }
        }
        Ok(keys.len())
    }

    pub fn count_for_agent(&self, agent: Option<&str>) -> usize {
        if self.extras.is_empty() {
            return self.index.count_for_agent(agent).unwrap_or(0);
        }
        let (total, by_agent) = self.cached_counts();
        match agent {
            None => total,
            Some(a) => by_agent.get(a).copied().unwrap_or(0),
        }
    }


    pub fn agents_with_sessions(&self) -> Vec<String> {
        if self.extras.is_empty() {
            return self.index.agents_with_sessions().unwrap_or_default();
        }
        let mut set = BTreeSet::new();
        for a in self.index.agents_with_sessions().unwrap_or_default() {
            set.insert(a);
        }
        for (_, idx) in &self.extras {
            for a in idx.agents_with_sessions().unwrap_or_default() {
                set.insert(a);
            }
        }
        set.into_iter().collect()
    }

    pub fn search(
        &self,
        query: &str,
        agent_filter: Option<&str>,
        directory_filter: Option<&str>,
        limit: usize,
    ) -> Vec<Session> {
        self.search_with_offset(query, agent_filter, directory_filter, 0, limit)
    }

    pub fn search_with_offset(
        &self,
        query: &str,
        agent_filter: Option<&str>,
        directory_filter: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Vec<Session> {
        self.search_result_with_offset(query, agent_filter, directory_filter, offset, limit)
            .unwrap_or_default()
    }

    pub fn search_result(
        &self,
        query: &str,
        agent_filter: Option<&str>,
        directory_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Session>> {
        self.search_result_with_offset(query, agent_filter, directory_filter, 0, limit)
    }

    pub fn search_result_with_offset(
        &self,
        query: &str,
        agent_filter: Option<&str>,
        directory_filter: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<Session>> {
        if self.extras.is_empty() {
            return self
                .index
                .search_with_offset(query, agent_filter, directory_filter, offset, limit)
                .map(|hits| hits.into_iter().map(|hit| hit.session).collect());
        }
        if limit == usize::MAX {
            let (merged, _) = self.merged_search(query, agent_filter, directory_filter, None)?;
            return Ok(merged.into_iter().skip(offset).collect());
        }
        let need = offset.saturating_add(limit);
        let mut k = need.max(1);
        loop {
            let (merged, any_truncated) =
                self.merged_search(query, agent_filter, directory_filter, Some(k))?;
            if merged.len() >= need || !any_truncated {
                return Ok(merged.into_iter().skip(offset).take(limit).collect());
            }
            let next_k = k.saturating_mul(2);
            if next_k == k {
                return Ok(merged.into_iter().skip(offset).take(limit).collect());
            }
            k = next_k;
        }
    }

    fn merged_search(
        &self,
        query: &str,
        agent_filter: Option<&str>,
        directory_filter: Option<&str>,
        per_index_limit: Option<usize>,
    ) -> Result<(Vec<Session>, bool)> {
        let mut by_key: HashMap<(String, String), (f32, Session)> = HashMap::new();
        let mut any_truncated = false;
        let local_total = self.index.total_len().unwrap_or(0).max(1);
        let local_limit = per_index_limit.map_or(local_total, |n| n.min(local_total));
        let local_hits = self
            .index
            .search_with_offset(query, agent_filter, directory_filter, 0, local_limit)?;
        if local_hits.len() >= local_limit && local_limit < local_total {
            any_truncated = true;
        }
        for hit in local_hits {
            let key = (hit.session.agent.clone(), hit.session.id.clone());
            by_key.insert(key, (hit.score, hit.session));
        }
        for (origin, idx) in &self.extras {
            let extra_total = idx.total_len().unwrap_or(0).max(1);
            let cap = per_index_limit.map_or(extra_total, |n| n.min(extra_total));
            if let Ok(hits) =
                idx.search_with_offset(query, agent_filter, directory_filter, 0, cap)
            {
                if hits.len() >= cap && cap < extra_total {
                    any_truncated = true;
                }
                for mut hit in hits {
                    hit.session.origin = origin.clone();
                    let key = (hit.session.agent.clone(), hit.session.id.clone());
                    by_key
                        .entry(key)
                        .and_modify(|(cur_score, cur_sess)| {
                            if prefer_session(&hit.session, cur_sess) {
                                *cur_score = hit.score.max(*cur_score);
                                *cur_sess = hit.session.clone();
                            }
                        })
                        .or_insert((hit.score, hit.session));
                }
            }
        }
        let mut ranked: Vec<(f32, Session)> = by_key.into_values().collect();
        if query.trim().is_empty() {
            ranked.sort_by(|a, b| b.1.timestamp.cmp(&a.1.timestamp));
        } else {
            ranked.sort_by(|a, b| {
                b.0.total_cmp(&a.0)
                    .then_with(|| b.1.timestamp.cmp(&a.1.timestamp))
            });
        }
        Ok((ranked.into_iter().map(|(_, s)| s).collect(), any_truncated))
    }
}


#[cfg(test)]
mod tests {
    use chrono::{Duration as ChronoDuration, Local};
    use tempfile::tempdir;

    use super::*;

    fn session(id: &str, agent: &str, title: &str, dir: &str, content: &str) -> Session {
        Session::new(id, agent, title, dir, Local::now(), content, 2)
    }

    fn session_at(
        id: &str,
        agent: &str,
        title: &str,
        dir: &str,
        content: &str,
        age: ChronoDuration,
    ) -> Session {
        Session::new(id, agent, title, dir, Local::now() - age, content, 2)
    }

    fn result_ids(engine: &SearchEngine, query: &str) -> Vec<String> {
        let mut ids: Vec<_> = engine
            .search(query, None, None, 10)
            .into_iter()
            .map(|session| session.id)
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn empty_query_returns_newest_sessions() {
        let temp = tempdir().unwrap();
        let index = SessionIndex::open(temp.path().join("index")).unwrap();
        index
            .rebuild(vec![
                session("a", "claude", "First", "/tmp/a", "one"),
                session("b", "codex", "Second", "/tmp/b", "two"),
            ])
            .unwrap();
        let engine = SearchEngine::from_index(index);
        assert_eq!(engine.search("", None, None, 10).len(), 2);
    }

    #[test]
    fn filters_by_agent_and_directory_keyword() {
        let temp = tempdir().unwrap();
        let index = SessionIndex::open(temp.path().join("index")).unwrap();
        index
            .rebuild(vec![
                session("a", "claude", "Auth bug", "/work/api", "token"),
                session("b", "codex", "Other", "/work/frontend", "button"),
            ])
            .unwrap();
        let engine = SearchEngine::from_index(index);
        let results = engine.search("agent:claude dir:api token", None, None, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "a");
    }

    #[test]
    fn plain_text_search_matches_directory_substrings() {
        let temp = tempdir().unwrap();
        let index = SessionIndex::open(temp.path().join("index")).unwrap();
        index
            .rebuild(vec![
                session("a", "claude", "Unrelated", "/work/backend", "alpha"),
                session("b", "codex", "Other", "/work/frontend", "button"),
            ])
            .unwrap();
        let engine = SearchEngine::from_index(index);

        let results = engine.search("backend", None, None, 10);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "a");
    }

    #[test]
    fn normalizes_typed_agent_filter_case() {
        let temp = tempdir().unwrap();
        let index = SessionIndex::open(temp.path().join("index")).unwrap();
        index
            .rebuild(vec![
                session("a", "claude", "Auth bug", "/work/api", "token"),
                session("b", "codex", "Other", "/work/frontend", "button"),
            ])
            .unwrap();
        let engine = SearchEngine::from_index(index);

        let results = engine.search("agent:CoDeX button", None, None, 10);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "b");
    }

    #[test]
    fn malformed_text_query_still_returns_lenient_matches() {
        let temp = tempdir().unwrap();
        let index = SessionIndex::open(temp.path().join("index")).unwrap();
        index
            .rebuild(vec![session(
                "a",
                "codex",
                "Fast resume search",
                "/work/fast-resume",
                "fast resume should keep matching while a quote is half typed",
            )])
            .unwrap();
        let engine = SearchEngine::from_index(index);

        let results = engine.search("\"fast", None, None, 10);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "a");
    }

    #[test]
    fn executes_keyword_filter_combinations() {
        let temp = tempdir().unwrap();
        let index = SessionIndex::open(temp.path().join("index")).unwrap();
        index
            .rebuild(vec![
                session_at(
                    "claude-recent",
                    "claude",
                    "Auth UI",
                    "/work/web-app",
                    "token",
                    ChronoDuration::hours(1),
                ),
                session_at(
                    "codex-recent",
                    "codex",
                    "API UI",
                    "/work/web-api",
                    "button",
                    ChronoDuration::hours(2),
                ),
                session_at(
                    "vibe-old",
                    "vibe",
                    "Old UI",
                    "/work/web-app",
                    "archive",
                    ChronoDuration::days(10),
                ),
                session_at(
                    "opencode-recent",
                    "opencode",
                    "CLI",
                    "/work/cli",
                    "terminal",
                    ChronoDuration::minutes(30),
                ),
            ])
            .unwrap();
        let engine = SearchEngine::from_index(index);

        assert_eq!(
            result_ids(&engine, "agent:claude,codex"),
            vec!["claude-recent", "codex-recent"]
        );
        assert_eq!(
            result_ids(&engine, "-agent:claude"),
            vec!["codex-recent", "opencode-recent", "vibe-old"]
        );
        assert_eq!(
            result_ids(&engine, "dir:!web-app"),
            vec!["codex-recent", "opencode-recent"]
        );
        assert_eq!(
            result_ids(&engine, "date:<3h"),
            vec!["claude-recent", "codex-recent", "opencode-recent"]
        );
        assert_eq!(result_ids(&engine, "date:>3d"), vec!["vibe-old"]);
        assert_eq!(
            result_ids(&engine, "agent:claude,codex dir:web date:<5h"),
            vec!["claude-recent", "codex-recent"]
        );
    }

    #[test]
    fn excludes_sessions_from_before_today() {
        let temp = tempdir().unwrap();
        let index = SessionIndex::open(temp.path().join("index")).unwrap();
        index
            .rebuild(vec![
                session_at(
                    "today",
                    "codex",
                    "Today",
                    "/work/today",
                    "current",
                    ChronoDuration::zero(),
                ),
                session_at(
                    "before-today",
                    "vibe",
                    "Before today",
                    "/work/archive",
                    "archive",
                    ChronoDuration::days(2),
                ),
            ])
            .unwrap();
        let engine = SearchEngine::from_index(index);

        assert_eq!(result_ids(&engine, "date:!today"), vec!["before-today"]);
    }

    #[test]
    fn extra_index_adaptive_top_k_survives_heavy_duplication() {
        let temp = tempdir().unwrap();
        let local = SessionIndex::open(temp.path().join("local")).unwrap();
        let extra = SessionIndex::open(temp.path().join("extra")).unwrap();
        let mut local_sessions = Vec::new();
        let mut extra_sessions = Vec::new();
        for i in 0..20 {
            let id = format!("dup-{i:02}");
            let age = ChronoDuration::seconds(i + 1);
            local_sessions.push(session_at(&id, "claude", &id, "/work", "shared", age));
            extra_sessions.push(session_at(&id, "claude", &id, "/work", "shared", age));
        }
        for i in 0..5 {
            let id = format!("extra-only-{i}");
            let age = ChronoDuration::seconds(100 + i);
            extra_sessions.push(session_at(&id, "codex", &id, "/work", "unique", age));
        }
        local.rebuild(local_sessions).unwrap();
        extra.rebuild(extra_sessions).unwrap();

        let engine = SearchEngine::from_index_with_extras(local, vec![("box".into(), extra)]);
        assert_eq!(engine.count_result("", None, None).unwrap(), 25);
        let page = engine
            .search_result_with_offset("", None, None, 0, 22)
            .unwrap();
        assert_eq!(page.len(), 22);
        assert_eq!(page[20].id, "extra-only-0");
        assert_eq!(page[21].id, "extra-only-1");
    }

    #[test]
    fn extra_index_cached_counts_updates_on_same_count_replacement() {
        let temp = tempdir().unwrap();
        let local = SessionIndex::open(temp.path().join("local")).unwrap();
        let extra = SessionIndex::open(temp.path().join("extra")).unwrap();
        local
            .rebuild(vec![session("a", "claude", "A", "/work", "one")])
            .unwrap();
        extra
            .rebuild(vec![session("b", "pi", "B", "/work", "two")])
            .unwrap();

        let engine =
            SearchEngine::from_index_with_extras(local.clone(), vec![("box".into(), extra)]);
        assert_eq!(engine.total_len(), 2);
        assert_eq!(engine.count_for_agent(Some("claude")), 1);
        assert_eq!(engine.count_for_agent(Some("codex")), 0);

        local
            .rebuild(vec![session("c", "codex", "C", "/work", "three")])
            .unwrap();
        local.reload().unwrap();
        assert_eq!(engine.total_len(), 2);
        assert_eq!(engine.count_for_agent(Some("claude")), 0);
        assert_eq!(engine.count_for_agent(Some("codex")), 1);
    }
}
