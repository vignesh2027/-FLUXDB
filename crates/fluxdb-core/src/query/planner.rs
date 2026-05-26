//! Query planner — converts a `SelectStatement` into an execution plan.

use crate::query::ast::*;
use crate::types::Timestamp;

/// Resolved time bounds and filters for a query.
#[derive(Debug, Clone)]
pub struct QueryPlan {
    pub series: Vec<String>,
    pub start: Timestamp,
    pub end: Timestamp,
    pub tag_filters: Vec<(String, String, bool)>, // (key, value, eq)
    pub fields: Vec<SelectField>,
    pub group_by: Vec<String>,
    pub every: Option<i64>,
    pub order_desc: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

impl QueryPlan {
    pub fn from_statement(stmt: SelectStatement) -> Self {
        let (start, end) = resolve_time_range(stmt.where_clause.as_ref());
        let tag_filters = extract_tag_filters(stmt.where_clause.as_ref());

        Self {
            series: stmt.from,
            start,
            end,
            tag_filters,
            fields: stmt.fields,
            group_by: stmt.group_by,
            every: stmt.every,
            order_desc: stmt.order_desc,
            limit: stmt.limit,
            offset: stmt.offset,
        }
    }
}

fn resolve_time_range(expr: Option<&WhereExpr>) -> (Timestamp, Timestamp) {
    match expr {
        None => (i64::MIN, i64::MAX),
        Some(e) => walk_time(e, i64::MIN, i64::MAX),
    }
}

fn walk_time(e: &WhereExpr, mut lo: Timestamp, mut hi: Timestamp) -> (Timestamp, Timestamp) {
    match e {
        WhereExpr::And(a, b) => {
            let (lo2, hi2) = walk_time(a, lo, hi);
            walk_time(b, lo2, hi2)
        }
        WhereExpr::Or(a, b) => {
            let (lo_a, hi_a) = walk_time(a, lo, hi);
            let (lo_b, hi_b) = walk_time(b, lo, hi);
            (lo_a.min(lo_b), hi_a.max(hi_b))
        }
        WhereExpr::TimeGt(t)  => { lo = lo.max(t.resolve() + 1); (lo, hi) }
        WhereExpr::TimeGte(t) => { lo = lo.max(t.resolve());     (lo, hi) }
        WhereExpr::TimeLt(t)  => { hi = hi.min(t.resolve());     (lo, hi) }
        WhereExpr::TimeLte(t) => { hi = hi.min(t.resolve() + 1); (lo, hi) }
        WhereExpr::TimeBetween(a, b) => {
            lo = lo.max(a.resolve());
            hi = hi.min(b.resolve() + 1);
            (lo, hi)
        }
        _ => (lo, hi),
    }
}

fn extract_tag_filters(expr: Option<&WhereExpr>) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    if let Some(e) = expr { walk_tags(e, &mut out); }
    out
}

fn walk_tags(e: &WhereExpr, out: &mut Vec<(String, String, bool)>) {
    match e {
        WhereExpr::And(a, b) | WhereExpr::Or(a, b) => {
            walk_tags(a, out);
            walk_tags(b, out);
        }
        WhereExpr::TagEq(k, v)  => out.push((k.clone(), v.clone(), true)),
        WhereExpr::TagNeq(k, v) => out.push((k.clone(), v.clone(), false)),
        _ => {}
    }
}
