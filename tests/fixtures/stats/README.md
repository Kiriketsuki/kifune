# Stats fixture

`events.jsonl` holds 200 synthetic log lines. `generate.py` writes it from
the rules below. `oracle.py` counts every stat again in Python, with no
code shared with `src/stats`. `tests/stats_golden.rs` asserts each value in
this file. The `expected*` files are the golden outputs.

The test clock is `2026-11-16T23:00:00+08:00` (unix 1794841200). Every line
has `tz_offset_min` 480.

## The rules

Run `k` goes from 0 to 69.

- Day: `k / 5` (integer division), plus 1 from day 9 on, so day 9 has no
  run. Run 69 moves to day 3. Day 0 is Monday 2026-11-02.
- Hour: `[9, 11, 14, 16, 21][k % 5]`. Repo: `[sample-repo, other-repo,
  tool-repo][k % 3]` (owners `octo-user`, `octo-user`, `octo-org`).
- Refused (guard, no sandbox): k = 5, 23. Failed after `create`, with a
  rollback `down` of 300 micro-USD and 30 s: k = 11, 41 (`clone`) and
  k = 17, 59 (`serve`).
- A linked run has a link time of `30000 + 2500 * (k % 8) + 100 * (k % 3)`
  ms and a lifetime of `600 + 60 * (k % 5)` s.
- Reason: `k % 10` of 0 to 4 is `user`, 5 to 7 is `idle`, 8 is `ttl`, 9
  is `never_used`.
- Cost: `10 * lifetime + k` micro-USD. The source is `list` when
  `k % 7 == 0`, else `usage`. Run 63 has no cost (`none`).
- A linked run that is not `never_used` has a `delegate` line with a job
  of `120 * (k % 6 + 1)` s.
- Extra lines: two retried `down` lines for k = 0 and 1 (cost 999999, which
  the reader must ignore) and two `untracked` deletes of 900 s and 5000
  micro-USD each, on day 7.

Line count: 70 `up` + 58 `delegate` + 72 `down` = 200.

## Expected values

### Totals

| Stat | Value | Hand count |
|---|---|---|
| runs | 68 | 70 `up` lines minus 2 refusals |
| refused | 2 | k = 5, 23 |
| failed | 4 | clone 2 (k = 11, 41), serve 2 (k = 17, 59) |
| linked | 64 | 68 - 4 |
| sandboxes deleted | 70 | 64 linked + 4 rollbacks + 2 untracked. The 2 retries count once |
| sandbox seconds | 48060 | All 70 k: `70 * 600 + 60 * 14 * (0+1+2+3+4)` = 50400. Minus the 6 unlinked k (k % 5 = 0, 3, 1, 1, 2, 4): `6 * 600 + 60 * 11` = 4260. Plus 4 * 30 + 2 * 900 = 1920 |
| cost | 466996 | Linked `10 * lifetime` = 461400, plus the linked k sum `2415 - 156` = 2259, minus run 63 (7863) = 455796. Plus 4 * 300 + 2 * 5000 = 11200 |
| with a cost | 69 | 70 minus run 63 |
| cost sources | usage 60, list 9, none 1 | list: k = 0, 7, ..., 56 (9 runs). none: k = 63 |

### Speed

| Stat | Value | Hand count |
|---|---|---|
| link count | 64 | linked runs |
| link p50 | 37700 ms | rank 32. The runs with `k % 8` of 0 to 3 number 9 + 7 + 9 + 7 = 32. The largest of them has `k % 8` = 3 and `k % 3` = 2: 30000 + 7500 + 200 |
| link p95 | 47600 ms | rank ceil(0.95 * 64) = 61. Ranks 58 to 64 have `k % 8` = 7: three of 47500, three of 47600, one of 47700 |
| link max | 47700 ms | k = 47 |
| histogram | 30-40 s: 32, 40-50 s: 32 | the split at `k % 8` = 4 |
| job count | 58 | 64 linked minus 6 `never_used` |
| job p50 | 360 s | job counts: 120 x12, 240 x10, 360 x12, 480 x9, 600 x11, 720 x4. Rank 29 falls in 360 (ranks 23 to 34) |
| job p95 | 720 s | rank ceil(0.95 * 58) = 56, in 720 (ranks 55 to 58) |
| job max | 720 s | |
| laptop relief | 21960 s | 1440 + 2400 + 4320 + 4320 + 6600 + 2880 |

### Records

| Stat | Value | Hand count |
|---|---|---|
| fastest link | 30000 ms, 2026-11-02, octo-user/sample-repo | k = 0, the earliest of k = 0, 24, 48 |
| longest job | 720 s, 2026-11-09, octo-org/tool-repo | `k % 6` = 5: k = 5, 23 refused, 11, 17 failed, 29 `never_used`. So k = 35, day 7 |
| cheapest run | 300, 2026-11-04, octo-org/tool-repo | the first rollback, k = 11 on day 2 |
| priciest run | 8469, 2026-11-05, octo-user/sample-repo | k = 69: lifetime 840, so 8400 + 69. It beats k = 64 (8464) |

### Habits

| Stat | Value | Hand count |
|---|---|---|
| active days | 14 | days 0 to 8 and 10 to 14 |
| streaks | current 5, longest 9 | today is day 14, so days 10 to 14. The longest is days 0 to 8 |
| busiest day | 2026-11-05, 6 runs | day 3: k = 15 to 19 plus k = 69 |
| punch card sum | 68 | one cell per run |
| Monday 09:00 | 3 | k = 0, 35, 65 (days 0, 7, 14). Refusals do not count |
| Wednesday 09:00 | 1 | k = 10 (day 2). Day 9 has no run |
| top repo | octo-user/sample-repo, 24 runs | `k % 3` = 0 gives 24 of the 70 k, and no refusal |

### Teardown and unit

| Stat | Value | Hand count |
|---|---|---|
| user | 32 | 35 k with `k % 10` in 0 to 4, minus k = 11, 23, 41 |
| idle | 19 | 21 minus k = 5, 17 |
| ttl | 7 | k = 8, 18, ..., 68 |
| never_used | 6 | 7 minus k = 59 |
| rollback | 4 | |
| untracked | 2 | |
| median idle before a reap | 637 s | 25 `idle` and `never_used` deletes with idle `600 + k`. Rank 13 is k = 37 |
| cost per sandbox | 6768 | 466996 / 69 = 6768.06 |

`oracle.py` computes the values that a hand count would take too long
for: the cost per repo (sample-repo 175765, other-repo 166982, tool-repo
124249, sum 466996) and the cost per job-minute (1132). The cost per repo
sums to the total cost, which the golden test checks.
