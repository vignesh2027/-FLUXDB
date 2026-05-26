//! Aggregate function implementations.

use crate::query::ast::AggregateFunc;

/// Compute an aggregate over a non-empty slice of f64 values.
pub fn compute(func: &AggregateFunc, values: &[f64]) -> Option<f64> {
    let values: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if values.is_empty() { return None; }

    let result = match func {
        AggregateFunc::Avg | AggregateFunc::Mean => {
            values.iter().sum::<f64>() / values.len() as f64
        }
        AggregateFunc::Sum => values.iter().sum(),
        AggregateFunc::Min => values.iter().cloned().fold(f64::INFINITY, f64::min),
        AggregateFunc::Max => values.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        AggregateFunc::Count => values.len() as f64,
        AggregateFunc::First => values[0],
        AggregateFunc::Last  => *values.last().unwrap(),
        AggregateFunc::Stddev => {
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
            var.sqrt()
        }
        AggregateFunc::Percentile(p) => {
            let mut sorted = values.clone();
            sorted.sort_by(f64::total_cmp);
            let idx = ((p / 100.0) * (sorted.len() - 1) as f64).floor() as usize;
            sorted[idx.min(sorted.len() - 1)]
        }
    };
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::ast::AggregateFunc::*;

    #[test]
    fn basic_aggregates() {
        let v = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(compute(&Avg,   &v), Some(3.0));
        assert_eq!(compute(&Sum,   &v), Some(15.0));
        assert_eq!(compute(&Min,   &v), Some(1.0));
        assert_eq!(compute(&Max,   &v), Some(5.0));
        assert_eq!(compute(&Count, &v), Some(5.0));
        assert_eq!(compute(&First, &v), Some(1.0));
        assert_eq!(compute(&Last,  &v), Some(5.0));
    }

    #[test]
    fn stddev() {
        let v = vec![2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
        let sd = compute(&Stddev, &v).unwrap();
        assert!((sd - 2.0).abs() < 1e-9);
    }

    #[test]
    fn percentile_p50() {
        let v: Vec<f64> = (1..=100).map(|i| i as f64).collect();
        let p50 = compute(&Percentile(50.0), &v).unwrap();
        assert_eq!(p50, 50.0);
    }

    #[test]
    fn nan_values_filtered() {
        let v = vec![1.0, f64::NAN, 3.0];
        assert_eq!(compute(&Avg, &v), Some(2.0));
    }

    #[test]
    fn empty_returns_none() {
        assert_eq!(compute(&Avg, &[]), None);
    }
}
