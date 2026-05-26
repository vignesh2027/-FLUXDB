//! AST node types for FluxQL.

use crate::types::Timestamp;

#[derive(Debug, Clone, PartialEq)]
pub struct SelectStatement {
    pub fields: Vec<SelectField>,
    pub from: Vec<String>,
    pub where_clause: Option<WhereExpr>,
    pub group_by: Vec<String>,
    pub every: Option<i64>,        // bucket width in nanoseconds
    pub order_desc: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SelectField {
    Wildcard,
    Field(String),
    Aggregate { func: AggregateFunc, field: String, alias: Option<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum AggregateFunc {
    Avg, Mean, Sum, Min, Max, Count, First, Last, Stddev,
    Percentile(f64),
}

impl AggregateFunc {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Avg | Self::Mean => "avg",
            Self::Sum    => "sum",
            Self::Min    => "min",
            Self::Max    => "max",
            Self::Count  => "count",
            Self::First  => "first",
            Self::Last   => "last",
            Self::Stddev => "stddev",
            Self::Percentile(_) => "percentile",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum WhereExpr {
    And(Box<WhereExpr>, Box<WhereExpr>),
    Or(Box<WhereExpr>, Box<WhereExpr>),
    TimeGt(TimeExpr),
    TimeGte(TimeExpr),
    TimeLt(TimeExpr),
    TimeLte(TimeExpr),
    TimeBetween(TimeExpr, TimeExpr),
    TagEq(String, String),
    TagNeq(String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum TimeExpr {
    Absolute(Timestamp),
    NowMinus(i64),   // now() - N nanoseconds
}

impl TimeExpr {
    pub fn resolve(&self) -> Timestamp {
        match self {
            Self::Absolute(ts) => *ts,
            Self::NowMinus(ns) => crate::types::ts::now() - ns,
        }
    }
}
