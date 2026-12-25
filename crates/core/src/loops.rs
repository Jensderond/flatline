//! Which statements repeat, and which of them run in the same loop.
//!
//! Together the loops hold the same statements as the N+1 candidates of `ddev apm analyze`, except schema
//! lookups: those have a finding of their own.

use std::collections::HashMap;

use crate::intervals::{Interval, bursts};
use crate::limits;
use crate::model::Model;

pub(crate) struct Loop {
    /// Indexes in `Model::statements`.
    pub statements: Vec<usize>,
    /// How often the loop went round: the most runs of a statement that runs once per round.
    pub rounds: usize,
    /// One run right after another. Otherwise they are spread over the request.
    pub in_a_row: bool,
}

struct Repeated {
    statement: usize,
    starts: Vec<u64>,
    in_a_row: bool,
}

pub(crate) fn find(model: &Model) -> Vec<Loop> {
    let mut repeated: Vec<Repeated> = (0..model.statements.len()).filter_map(|s| repeated(model, s)).collect();
    // The first of a loop is the one that runs least, so about once per round. The others have to keep pace with it.
    repeated.sort_by_key(|row| (row.starts.len(), row.starts[0]));
    let mut loops: Vec<(Vec<u64>, Loop)> = Vec::new();
    for row in repeated {
        let joined = loops
            .iter_mut()
            .find_map(|(first, found)| Some((per_round(first, &row.starts)?, found)));
        match joined {
            Some((per_round, found)) => {
                if per_round == 1 {
                    found.rounds = found.rounds.max(row.starts.len());
                }
                found.in_a_row |= row.in_a_row;
                found.statements.push(row.statement);
            }
            None => {
                let found = Loop {
                    statements: vec![row.statement],
                    rounds: row.starts.len(),
                    in_a_row: row.in_a_row,
                };
                loops.push((row.starts, found));
            }
        }
    }
    loops.into_iter().map(|(_, found)| found).collect()
}

/// How often the one runs in each round of the other, if they run in one loop. When in doubt they don't: a
/// statement that is in two loops belongs to neither.
fn per_round(first: &[u64], other: &[u64]) -> Option<usize> {
    // A round can skip the first one, so for once per round it works both ways.
    keeps_pace(first, other).or_else(|| keeps_pace(other, first).filter(|runs| *runs == 1))
}

/// The same number of runs of `other` after nearly every run of `first`, and few that don't fit.
fn keeps_pace(first: &[u64], other: &[u64]) -> Option<usize> {
    let mut rounds: HashMap<usize, usize> = HashMap::new();
    let mut before = other.partition_point(|start| *start < first[0]);
    for i in 0..first.len() {
        let until = match first.get(i + 1) {
            Some(next) => other.partition_point(|start| start < next),
            None => other.len(),
        };
        *rounds.entry(until - before).or_default() += 1;
        before = until;
    }
    let (runs, rounds) = rounds.into_iter().max_by_key(|(runs, rounds)| (*rounds, *runs))?;
    let enough = |part: usize, all: usize| part as f64 >= all as f64 * limits::SAME_LOOP_ROUNDS;
    let fits = (1..=limits::RUNS_PER_ROUND).contains(&runs);
    (fits && enough(rounds, first.len()) && enough(rounds * runs, other.len())).then_some(runs)
}

/// A statement that runs often enough, one run at a time.
fn repeated(model: &Model, statement: usize) -> Option<Repeated> {
    let row = &model.statements[statement];
    let count = row.runs.len();
    if row.schema || count < limits::REPEATED_QUERY {
        return None;
    }
    let runs: Vec<Interval> = row
        .runs
        .iter()
        .map(|q| (model.queries[*q].start, model.queries[*q].end))
        .collect();
    let window = crate::intervals::hull(&runs);
    let busy: u64 = runs.iter().map(|(start, end)| end - start).sum();
    // Queries that overlap don't run one after another, so they are no loop.
    if busy as f64 > (window.1 - window.0).max(1) as f64 * 1.05 {
        return None;
    }
    Some(Repeated {
        statement,
        starts: runs.iter().map(|run| run.0).collect(),
        in_a_row: in_a_row(model, &row.runs, &runs),
    })
}

/// Enough runs without a long pause, and without much unrelated work in between: queries that run only
/// once there. What a loop does itself comes back every round, so that is no interruption.
fn in_a_row(model: &Model, queries: &[usize], runs: &[Interval]) -> bool {
    bursts(runs)
        .into_iter()
        .filter(|burst| burst.len() >= limits::REPEATED_QUERY)
        .any(|burst| {
            let mut seen: HashMap<usize, usize> = HashMap::new();
            for query in &model.queries[queries[burst.start]..=queries[burst.end - 1]] {
                *seen.entry(query.statement).or_default() += 1;
            }
            let interruptions = seen.values().filter(|count| **count == 1).count();
            interruptions * 2 < burst.len()
        })
}
