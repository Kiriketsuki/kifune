//! Order statistics and the link-time histogram. Every function is pure.

use serde::Serialize;

/// p50, p95 and max of a sample, by the nearest-rank rule.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Dist {
    pub count: u64,
    pub p50: u64,
    pub p95: u64,
    pub max: u64,
}

/// Returns the nearest-rank percentile `p` (1 to 100) of `sorted`. The rank
/// is `ceil(p / 100 * n)`, so p100 is the max and every result is a real
/// sample value. An empty sample gives `None`.
pub fn nearest_rank(sorted: &[u64], p: u64) -> Option<u64> {
    let n = sorted.len() as u64;
    if n == 0 {
        return None;
    }
    let rank = (p.clamp(1, 100) * n).div_ceil(100).max(1);
    usize::try_from(rank - 1)
        .ok()
        .and_then(|i| sorted.get(i))
        .copied()
}

/// Returns the distribution of `values`, or `None` for an empty sample.
pub fn dist(values: &[u64]) -> Option<Dist> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    Some(Dist {
        count: sorted.len() as u64,
        p50: nearest_rank(&sorted, 50)?,
        p95: nearest_rank(&sorted, 95)?,
        max: *sorted.last()?,
    })
}

/// One histogram bar. `hi_secs` is `None` for the open last bucket.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Bucket {
    pub lo_secs: u64,
    pub hi_secs: Option<u64>,
    pub count: u64,
}

/// The link-time bucket edges in seconds. A link takes about 40 s, so the
/// buckets are narrow there and wide in the tail.
pub const LINK_EDGES: [u64; 8] = [0, 20, 30, 40, 50, 60, 90, 120];

/// Counts `values_ms` into the buckets that `edges` (seconds) start. The
/// last bucket is open. A value lands in the bucket whose start is the
/// largest edge at or below it.
pub fn histogram(values_ms: &[u64], edges: &[u64]) -> Vec<Bucket> {
    edges
        .iter()
        .enumerate()
        .map(|(i, &lo)| {
            let hi = edges.get(i + 1).copied();
            let count = values_ms
                .iter()
                .filter(|&&ms| {
                    let s = ms / 1000;
                    s >= lo && hi.is_none_or(|h| s < h)
                })
                .count() as u64;
            Bucket {
                lo_secs: lo,
                hi_secs: hi,
                count,
            }
        })
        .collect()
}

/// Sums with saturation, so a hostile peer value cannot overflow a total.
pub fn sat_sum(values: impl IntoIterator<Item = u64>) -> u64 {
    values.into_iter().fold(0, u64::saturating_add)
}

/// Divides and rounds to the nearest whole number. A zero divisor gives
/// `None`.
pub fn div_round(num: u64, den: u64) -> Option<u64> {
    if den == 0 {
        return None;
    }
    let (n, d) = (u128::from(num), u128::from(den));
    u64::try_from((2 * n + d) / (2 * d)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_by_hand() {
        let v = [15, 20, 35, 40, 50];
        assert_eq!(nearest_rank(&v, 50), Some(35));
        assert_eq!(nearest_rank(&v, 95), Some(50));
        assert_eq!(nearest_rank(&v, 100), Some(50));
        assert_eq!(nearest_rank(&v, 1), Some(15));
        assert_eq!(nearest_rank(&[], 50), None);
        assert_eq!(nearest_rank(&[7], 95), Some(7));
    }

    #[test]
    fn dist_and_histogram() {
        let d = dist(&[40, 10, 30, 20]).unwrap();
        assert_eq!((d.count, d.p50, d.p95, d.max), (4, 20, 40, 40));
        assert!(dist(&[]).is_none());
        let h = histogram(&[19_999, 20_000, 500_000], &[0, 20, 120]);
        let counts: Vec<u64> = h.iter().map(|b| b.count).collect();
        assert_eq!(counts, [1, 1, 1]);
        assert_eq!(h[2].hi_secs, None);
    }

    #[test]
    fn div_round_halves_up() {
        assert_eq!(div_round(5, 2), Some(3));
        assert_eq!(div_round(4, 3), Some(1));
        assert_eq!(div_round(1, 0), None);
    }
}
