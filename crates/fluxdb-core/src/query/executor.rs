//! Query executor — runs a `QueryPlan` against a `DB` and returns results.

use std::collections::BTreeMap;

use crate::db::DB;
use crate::error::FluxResult;
use crate::query::aggregates::compute;
use crate::query::ast::{AggregateFunc, SelectField};
use crate::query::parser::Parser;
use crate::query::planner::QueryPlan;
use crate::types::{QueryResult, Row, SeriesKey, SeriesResult, Timestamp, Value};

pub struct Executor<'a> {
    db: &'a DB,
}

impl<'a> Executor<'a> {
    pub fn new(db: &'a DB) -> Self { Self { db } }

    pub fn execute(&self, sql: &str) -> FluxResult<QueryResult> {
        let stmt = Parser::parse(sql)?;
        let plan = QueryPlan::from_statement(stmt);
        self.run_plan(&plan)
    }

    fn run_plan(&self, plan: &QueryPlan) -> FluxResult<QueryResult> {
        let mut results = Vec::new();

        for series_name in &plan.series {
            // Match tag filters against known series.
            let matched = self.match_series(series_name, &plan.tag_filters);

            for series_key in matched {
                let rows = self.db.scan(&series_key, plan.start, plan.end)?;
                if rows.is_empty() { continue; }

                // Determine field names from scan result.
                let field_names = self.db
                    .engine_ref()
                    .index()
                    .segments_for(&series_key, plan.start, plan.end)
                    .iter()
                    .flat_map(|m| m.field_names.clone())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .chain(
                        self.db.engine_ref().memtable()
                            .series_keys()
                            .into_iter()
                            .flat_map(|_| Vec::<String>::new())
                    )
                    .collect::<Vec<_>>();

                let has_aggs = plan.fields.iter().any(|f| matches!(f, SelectField::Aggregate { .. }));
                let result = if plan.every.is_some() || !plan.group_by.is_empty() || has_aggs {
                    self.aggregate_rows(&series_key, &rows, plan, &field_names)?
                } else {
                    self.raw_rows(&series_key, &rows, plan, &field_names)?
                };

                results.push(result);
            }
        }

        Ok(QueryResult { results })
    }

    fn raw_rows(
        &self,
        series: &SeriesKey,
        rows: &[crate::storage::segment_reader::SegmentRow],
        plan: &QueryPlan,
        _field_names: &[String],
    ) -> FluxResult<SeriesResult> {
        let mut result_rows: Vec<Row> = rows
            .iter()
            .map(|r| Row {
                timestamp: r.timestamp,
                tags: series.tags.clone(),
                fields: r.values
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        v.map(|val| (format!("field_{i}"), Value::Float(val)))
                    })
                    .collect(),
            })
            .collect();

        if plan.order_desc { result_rows.reverse(); }

        let offset = plan.offset.unwrap_or(0);
        if offset < result_rows.len() {
            result_rows = result_rows.split_off(offset);
        } else {
            result_rows.clear();
        }
        if let Some(lim) = plan.limit {
            result_rows.truncate(lim);
        }

        Ok(SeriesResult {
            series: series.clone(),
            columns: vec!["time".into()],
            rows: result_rows,
        })
    }

    fn aggregate_rows(
        &self,
        series: &SeriesKey,
        rows: &[crate::storage::segment_reader::SegmentRow],
        plan: &QueryPlan,
        _field_names: &[String],
    ) -> FluxResult<SeriesResult> {
        // Bucket rows by time window.
        let bucket_width = plan.every.unwrap_or(i64::MAX);

        // Group rows into (bucket_start → values vec).
        let mut buckets: BTreeMap<Timestamp, Vec<f64>> = BTreeMap::new();
        for row in rows {
            let bucket = if bucket_width < i64::MAX {
                (row.timestamp / bucket_width) * bucket_width
            } else {
                plan.start
            };
            let vals = buckets.entry(bucket).or_default();
            for v in &row.values {
                if let Some(val) = v { vals.push(*val); }
            }
        }

        // Determine which aggregate functions to apply.
        let agg_funcs: Vec<(&AggregateFunc, &str)> = plan.fields.iter()
            .filter_map(|f| match f {
                SelectField::Aggregate { func, field, alias } => {
                    let col = alias.as_deref().unwrap_or(field.as_str());
                    Some((func, col))
                }
                _ => None,
            })
            .collect();

        let use_avg = agg_funcs.is_empty();
        let fallback = AggregateFunc::Avg;

        let mut result_rows = Vec::with_capacity(buckets.len());
        for (bucket_ts, vals) in &buckets {
            let mut fields = BTreeMap::new();
            if use_avg {
                if let Some(v) = compute(&fallback, vals) {
                    fields.insert("avg".to_owned(), Value::Float(v));
                }
            } else {
                for (func, col) in &agg_funcs {
                    if let Some(v) = compute(func, vals) {
                        fields.insert(col.to_string(), Value::Float(v));
                    }
                }
            }
            result_rows.push(Row {
                timestamp: *bucket_ts,
                tags: series.tags.clone(),
                fields,
            });
        }

        if plan.order_desc { result_rows.reverse(); }
        if let Some(lim) = plan.limit { result_rows.truncate(lim); }

        Ok(SeriesResult {
            series: series.clone(),
            columns: vec!["time".into(), "value".into()],
            rows: result_rows,
        })
    }

    fn match_series(&self, name: &str, filters: &[(String, String, bool)]) -> Vec<SeriesKey> {
        self.db
            .series()
            .into_iter()
            .filter(|k| {
                k.measurement == name
                    && filters.iter().all(|(fk, fv, eq)| {
                        let tag_val = k.tags.get(fk).map(|s| s.as_str()).unwrap_or("");
                        if *eq { tag_val == fv } else { tag_val != fv }
                    })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DB;
    use crate::types::{SeriesKey, WriteEntry, ts};
    use tempfile::TempDir;

    #[test]
    fn execute_simple_scan() {
        let dir = TempDir::new().unwrap();
        let db = DB::open(dir.path()).unwrap();
        let now = ts::now();

        for i in 0..5i64 {
            db.write(WriteEntry::new(SeriesKey::new("cpu"), now + i)
                .with_field("usage", i as f64 * 0.1)).unwrap();
        }

        let exec = Executor::new(&db);
        let result = exec.execute("SELECT usage FROM cpu").unwrap();
        assert!(!result.results.is_empty());
    }

    #[test]
    fn execute_aggregate() {
        let dir = TempDir::new().unwrap();
        let db = DB::open(dir.path()).unwrap();
        let now = ts::now();
        for i in 0..100i64 {
            db.write(WriteEntry::new(SeriesKey::new("temp"), now + i)
                .with_field("c", i as f64)).unwrap();
        }
        let exec = Executor::new(&db);
        let result = exec.execute(
            &format!("SELECT avg(c) FROM temp WHERE time > {}", now - 1)
        ).unwrap();
        assert!(!result.results.is_empty());
    }
}
