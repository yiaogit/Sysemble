use std::collections::BTreeSet;

use sysemble_api::BisectClass;

use super::{At, Ending, Next, Search};

/// Run a search over `n` candidates where candidates from `first_bad` on
/// are bad and those in `skipped` cannot be built; the good end is good
/// unless `good_end` says otherwise. Returns the ending and the steps tried.
fn run(
    n: usize,
    first_bad: usize,
    skipped: &BTreeSet<usize>,
    good_end: BisectClass,
    limit: u32,
) -> (Ending, Vec<At>) {
    let mut search = Search::with_limit(n, limit);
    let mut tried = Vec::new();
    loop {
        match search.next() {
            Next::Done(ending) => return (ending, tried),
            Next::Try(at) => {
                tried.push(at);
                let (class, judged) = match at {
                    At::GoodEnd => (good_end, true),
                    At::Candidate(index) if skipped.contains(&index) => {
                        (BisectClass::Skipped, false)
                    }
                    At::Candidate(index) if index >= first_bad => (BisectClass::Bad, true),
                    At::Candidate(_) => (BisectClass::Good, true),
                };
                search.record(at, class, judged);
            }
        }
    }
}

#[test]
fn the_small_repository_of_the_contract_finds_its_fifth_commit() {
    // Commits 1..=8, good = 1, bad = 8: candidates are commits 2..=8 at
    // positions 0..=6; commit 5 is position 3.
    let (ending, tried) = run(7, 3, &BTreeSet::new(), BisectClass::Good, 64);
    assert_eq!(
        ending,
        Ending::Found {
            first_bad: 3,
            last_good: Some(2)
        }
    );
    // Good end, bad end, commit 4, commit 6, commit 5.
    assert_eq!(
        tried,
        vec![
            At::GoodEnd,
            At::Candidate(6),
            At::Candidate(2),
            At::Candidate(4),
            At::Candidate(3)
        ]
    );
}

#[test]
fn a_broken_build_on_the_sixth_commit_still_finds_the_fifth() {
    let skipped: BTreeSet<usize> = [4].into();
    let (ending, tried) = run(7, 3, &skipped, BisectClass::Good, 64);
    assert_eq!(
        ending,
        Ending::Found {
            first_bad: 3,
            last_good: Some(2)
        }
    );
    // After commit 6 is skipped, the good side comes first: commit 5.
    assert_eq!(&tried[3..], &[At::Candidate(4), At::Candidate(3)]);
}

#[test]
fn ends_given_the_wrong_way_round_are_invalid_after_both_were_tried() {
    let (ending, tried) = run(7, 0, &BTreeSet::new(), BisectClass::Bad, 64);
    assert_eq!(ending, Ending::EndpointsInvalid);
    assert_eq!(tried, vec![At::GoodEnd, At::Candidate(6)]);
    // A bad end that is good.
    let (ending, _) = run(7, 7, &BTreeSet::new(), BisectClass::Good, 64);
    assert_eq!(ending, Ending::EndpointsInvalid);
    // A bad end that does not build.
    let skipped: BTreeSet<usize> = [6].into();
    let (ending, _) = run(7, 3, &skipped, BisectClass::Good, 64);
    assert_eq!(ending, Ending::EndpointsInvalid);
}

#[test]
fn one_candidate_is_found_once_the_ends_hold() {
    let (ending, tried) = run(1, 0, &BTreeSet::new(), BisectClass::Good, 64);
    assert_eq!(
        ending,
        Ending::Found {
            first_bad: 0,
            last_good: None
        }
    );
    assert_eq!(tried.len(), 2);
}

#[test]
fn every_first_bad_position_is_found_without_skips() {
    for n in [1usize, 2, 3, 7, 64, 1000, 10_000] {
        for first_bad in 0..n {
            let (ending, tried) = run(n, first_bad, &BTreeSet::new(), BisectClass::Good, 64);
            assert_eq!(
                ending,
                Ending::Found {
                    first_bad,
                    last_good: first_bad.checked_sub(1)
                },
                "n {n}, first bad {first_bad}"
            );
            let bound = 2 + (usize::BITS - n.leading_zeros()) as usize;
            assert!(tried.len() <= bound, "n {n}: {} steps", tried.len());
        }
    }
}

#[test]
fn skipped_candidates_next_to_the_first_bad_leave_it_ambiguous() {
    // Candidates 2 and 3 cannot be built and 3 is the first bad: either
    // could be.
    let skipped: BTreeSet<usize> = [2, 3].into();
    let (ending, _) = run(7, 3, &skipped, BisectClass::Good, 64);
    assert_eq!(
        ending,
        Ending::Ambiguous {
            remaining: 2..=4,
            last_good: Some(1)
        }
    );
}

#[test]
fn a_range_that_never_builds_is_ambiguous_between_the_ends() {
    let skipped: BTreeSet<usize> = (0..6).collect();
    let (ending, tried) = run(7, 3, &skipped, BisectClass::Good, 64);
    assert_eq!(
        ending,
        Ending::Ambiguous {
            remaining: 0..=6,
            last_good: None
        }
    );
    // Every candidate between the ends was tried once.
    assert_eq!(tried.len(), 2 + 6);
}

#[test]
fn the_limit_counts_verdicts_and_stops_with_what_is_known() {
    // Four verdicts: both ends and two more, over 1000 candidates.
    let (ending, tried) = run(1000, 700, &BTreeSet::new(), BisectClass::Good, 4);
    assert_eq!(tried.len(), 4);
    match ending {
        Ending::Ambiguous {
            remaining,
            last_good,
        } => {
            assert!(remaining.contains(&700));
            assert_eq!(last_good, Some(*remaining.start() - 1));
        }
        other => panic!("{other:?}"),
    }
    // Skipped builds are not verdicts.
    let skipped: BTreeSet<usize> = (400..600).collect();
    let (_, tried) = run(1000, 700, &skipped, BisectClass::Good, 4);
    assert!(tried.len() > 4);
}

#[test]
fn what_remains_is_known_only_once_the_ends_hold() {
    let mut search = Search::new(7);
    assert_eq!(search.remaining(), None);
    search.record(At::GoodEnd, BisectClass::Good, true);
    assert_eq!(search.remaining(), None);
    search.record(At::Candidate(6), BisectClass::Bad, true);
    assert_eq!(search.remaining(), Some(0..=6));
    search.record(At::Candidate(2), BisectClass::Good, true);
    assert_eq!(search.remaining(), Some(3..=6));
    assert_eq!(search.verdicts(), 3);
}

#[test]
#[should_panic(expected = "not one still to try")]
fn a_step_outside_the_open_range_is_a_mistake_of_the_caller() {
    let mut search = Search::new(7);
    search.record(At::GoodEnd, BisectClass::Good, true);
    search.record(At::Candidate(6), BisectClass::Bad, true);
    search.record(At::Candidate(2), BisectClass::Good, true);
    search.record(At::Candidate(1), BisectClass::Good, true);
}
