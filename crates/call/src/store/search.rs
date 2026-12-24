//! Literal search with a bounded path for strings shorter than one trigram.
use super::*;
use regex::RegexBuilder;
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Debug)]
pub struct Hit {
    pub id: Id,
    pub call: Id,
    pub name: String,
    pub excerpt: String,
}

fn excerpt(body: &str, at: usize) -> String {
    let start = body[..at].char_indices().rev().nth(27).map_or(0, |p| p.0);
    let mut s = String::new();
    if start != 0 {
        s.push('…');
    }
    let mut chars = body[start..].chars();
    s.extend(
        chars
            .by_ref()
            .take(90)
            .map(|c| if c.is_whitespace() { ' ' } else { c }),
    );
    if chars.next().is_some() {
        s.push('…');
    }
    s
}

fn phrase(q: &str) -> String {
    format!("\"{}\"", q.replace('"', "\"\""))
}

fn literal(q: &str) -> Result<regex::Regex> {
    RegexBuilder::new(&regex::escape(q))
        .case_insensitive(true)
        .build()
        .map_err(|_| Error::Invalid("Search phrase is too long"))
}

/// Display highlights use the original message and the same literal Unicode
/// comparison as search. Keep pathological many-match inputs bounded.
pub fn highlights(body: &str, query: &str) -> Result<Vec<std::ops::Range<usize>>> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(vec![]);
    }
    Ok(literal(q)?
        .find_iter(body)
        .take(128)
        .map(|m| m.range())
        .collect())
}

pub fn match_excerpt(body: &str, query: &str) -> Result<Option<String>> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(None);
    }
    Ok(literal(q)?.find(body).map(|m| excerpt(body, m.start())))
}

impl Store {
    pub fn search(&self, query: &str, scope: Option<Id>) -> Result<Vec<Id>> {
        let mut ids = vec![];
        search(&self.0, query, scope, &|| false, |id, _, _| {
            ids.push(id);
            Ok(())
        })?;
        Ok(ids)
    }
}

impl Reader {
    /// In-call navigation walks the complete ranked list. Retain only
    /// IDs, never every transcript or excerpt. Very short queries share
    /// the bounded recent window used by the global picker.
    pub fn find_in_call(&self, query: &str, call: Id, cancel: Arc<AtomicBool>) -> Result<Vec<Id>> {
        self.snapshot(cancel, |db, cancelled| {
            find_in_call(db, query, call, cancelled)
        })
    }
    /// Use the same snapshot for ranking and excerpts. A hit can be opened
    /// only by its actual message id, never by matching the excerpt again.
    pub fn search(
        &self,
        query: &str,
        scope: Option<Id>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Vec<Hit>> {
        self.snapshot(cancel, |db, check| {
            let mut hits = Vec::new();
            search(db, query, scope, check, |id, r, matcher| {
                let body = r
                    .get_ref("body")?
                    .as_str()
                    .map_err(|_| Error::Invalid("invalid message text"))?;
                let at = matcher.find(body).map_or(0, |m| m.start());
                hits.push(Hit {
                    id,
                    call: r.get("conversation")?,
                    name: r.get("name")?,
                    excerpt: excerpt(body, at),
                });
                Ok(())
            })?;
            Ok(hits)
        })
    }
}

pub(super) fn find_in_call(
    db: &Connection,
    query: &str,
    call: Id,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Id>> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(vec![]);
    }
    if q.contains('\0') {
        return Err(Error::Invalid("Use a search term without null characters"));
    }
    let matcher = literal(q)?;
    let mut ids = vec![];
    if q.chars().take(3).count() < 3 {
        let mut stmt=db.prepare("SELECT id,body FROM message WHERE conversation=? AND NOT hidden ORDER BY id DESC LIMIT 4096")?;
        let mut rows = stmt.query([call])?;
        while let Some(r) = rows.next()? {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let body = r
                .get_ref(1)?
                .as_str()
                .map_err(|_| Error::Invalid("invalid message text"))?;
            if matcher.is_match(body) {
                ids.push(r.get(0)?);
            }
        }
    } else {
        let mut stmt = db.prepare(
            "SELECT m.id FROM search JOIN message m ON m.id=search.rowid
                    WHERE m.conversation=?1 AND NOT m.hidden AND search MATCH ?2
                    ORDER BY rank,m.id DESC",
        )?;
        let mut rows = stmt.query(params![call, phrase(q)])?;
        while let Some(r) = rows.next()? {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            ids.push(r.get(0)?);
        }
    }
    Ok(ids)
}

fn search(
    db: &Connection,
    query: &str,
    scope: Option<Id>,
    cancelled: &dyn Fn() -> bool,
    mut hit: impl FnMut(Id, &Row<'_>, &regex::Regex) -> Result<()>,
) -> Result<()> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(());
    }
    if q.contains('\0') {
        return Err(Error::Invalid("Use a search term without null characters"));
    }
    let matcher = literal(q)?;
    let short = q.chars().take(3).count() < 3;
    // Separate predicates allow a scoped short search to walk the
    // (conversation,id) index rather than scan other people's calls.
    let restriction = if scope.is_some() {
        "m.conversation=?1"
    } else {
        "?1 IS NULL AND NOT EXISTS(SELECT 1 FROM sidequest WHERE child=m.conversation)"
    };
    let sql = if short {
        format!(
            "SELECT m.id,m.conversation,m.name,m.body FROM message m
            WHERE NOT m.hidden AND {restriction} ORDER BY m.id DESC LIMIT 4096"
        )
    } else {
        format!(
            "WITH found(id,score) AS MATERIALIZED (
           SELECT m.id,rank FROM search JOIN message m ON m.id=search.rowid
           WHERE {restriction} AND search MATCH ?2 ORDER BY rank,m.id DESC LIMIT 100
        ) SELECT m.id,m.conversation,m.name,m.body FROM found f CROSS JOIN message m ON m.id=f.id
          ORDER BY f.score,m.id DESC"
        )
    };
    let mut stmt = db.prepare_cached(&sql)?;
    let mut rows = if short {
        stmt.query([scope])?
    } else {
        stmt.query(params![scope, phrase(q)])?
    };
    let mut count = 0;
    while let Some(r) = rows.next()? {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        if short {
            // SQLite's built-in lower() is ASCII only. Keep this Unicode
            // match on the borrowed row and discard misses immediately.
            let body = r
                .get_ref("body")?
                .as_str()
                .map_err(|_| Error::Invalid("invalid message text"))?;
            if !matcher.is_match(body) {
                continue;
            }
        }
        hit(r.get(0)?, r, &matcher)?;
        count += 1;
        if count >= 100 {
            break;
        }
    }
    Ok(())
}
