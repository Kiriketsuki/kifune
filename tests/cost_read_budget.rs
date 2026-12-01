//! A boat that never answers must not hold a delete for long. The stats
//! cost reads run before each delete, so the live client bounds them.

use std::net::TcpListener;
use std::time::{Duration, Instant};

use kifune::boat::{BoatApi, HttpBoat};

/// The delete budget from the review rule, plus a margin for a slow CI
/// runner.
const BUDGET: Duration = Duration::from_secs(5);
const MARGIN: Duration = Duration::from_secs(2);

/// Accepts connections and never answers. The listener stays alive while
/// the test runs, so each request waits until its own timeout.
fn silent_server() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, format!("http://127.0.0.1:{port}/api/v1"))
}

#[test]
fn a_silent_boat_holds_both_cost_reads_to_the_budget() {
    let (_listener, base) = silent_server();
    let boat = HttpBoat::new(base, "test-only-key".into());
    let start = Instant::now();
    assert!(boat.usage("bx_example1").is_err());
    assert!(boat.listed_with_cost("bx_example1").is_err());
    let took = start.elapsed();
    assert!(took <= BUDGET + MARGIN, "the cost reads took {took:?}");
}
