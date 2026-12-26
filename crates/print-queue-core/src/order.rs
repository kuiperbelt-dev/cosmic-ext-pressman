//! The queue's order, and which priorities to change to move a job.
//!
//! CUPS prints by priority (1 to 100, higher first), then by job number. To move a job up it
//! is raised above the jobs it passes. To move one down, the jobs it drops behind are raised
//! instead: a lowered job would also fall behind everything sent later.

use std::cmp::Ordering;

pub const MAX_PRIORITY: i32 = 100;
pub const MIN_PRIORITY: i32 = 1;

/// A waiting or held job, as far as ordering goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub id: i32,
    pub priority: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub id: i32,
    pub priority: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// No such job among the waiting ones.
    Missing,
    /// The priorities cannot express the order.
    NoRoom,
}

/// Which of two jobs, as (priority, number), prints first.
pub fn queue_order(a: (i32, i32), b: (i32, i32)) -> Ordering {
    b.0.cmp(&a.0).then(a.1.cmp(&b.1))
}

fn before(a: &Entry, b: &Entry) -> bool {
    queue_order((a.priority, a.id), (b.priority, b.id)) == Ordering::Less
}

/// Priority changes that move job `id` to position `to` of `queue`, which holds one printer's
/// waiting and held jobs in printing order. Changes come in the new printing order.
pub fn plan_move(queue: &[Entry], id: i32, to: usize) -> Result<Vec<Change>, Blocked> {
    let from = queue
        .iter()
        .position(|e| e.id == id)
        .ok_or(Blocked::Missing)?;
    let to = to.min(queue.len() - 1);
    if from == to {
        return Ok(Vec::new());
    }
    let mut wanted = queue.to_vec();
    let moved = wanted.remove(from);
    wanted.insert(to, moved);
    let old: Vec<i32> = wanted.iter().map(|e| e.priority).collect();

    // From the bottom up, raise whatever does not yet come before the job after it.
    for i in (0..wanted.len() - 1).rev() {
        let next = wanted[i + 1];
        if !before(&wanted[i], &next) {
            let needed = next.priority + i32::from(wanted[i].id > next.id);
            wanted[i].priority = needed.min(MAX_PRIORITY);
        }
    }
    // Where the top had no room left, the jobs below go down.
    for i in 1..wanted.len() {
        let prev = wanted[i - 1];
        if !before(&prev, &wanted[i]) {
            let allowed = prev.priority - i32::from(wanted[i].id < prev.id);
            if allowed < MIN_PRIORITY {
                return Err(Blocked::NoRoom);
            }
            wanted[i].priority = allowed;
        }
    }

    let mut changes = Vec::new();
    for (entry, old) in wanted.iter().zip(old) {
        if entry.priority != old {
            changes.push(Change {
                id: entry.id,
                priority: entry.priority,
            });
        }
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(jobs: &[(i32, i32)]) -> Vec<Entry> {
        jobs.iter()
            .map(|&(id, priority)| Entry { id, priority })
            .collect()
    }

    fn changes(list: &[(i32, i32)]) -> Vec<Change> {
        list.iter()
            .map(|&(id, priority)| Change { id, priority })
            .collect()
    }

    #[test]
    fn priority_then_number() {
        assert_eq!(queue_order((60, 9), (50, 1)), Ordering::Less);
        assert_eq!(queue_order((50, 1), (50, 2)), Ordering::Less);
        assert_eq!(queue_order((50, 2), (50, 1)), Ordering::Greater);
    }

    #[test]
    fn moving_up_raises_only_the_moved_job() {
        let q = queue(&[(1, 50), (2, 50), (3, 50)]);
        assert_eq!(plan_move(&q, 3, 0), Ok(changes(&[(3, 51)])));
        // To second place: job 1 goes up too, to stay ahead of the raised one.
        assert_eq!(plan_move(&q, 3, 1), Ok(changes(&[(1, 51), (3, 51)])));
    }

    #[test]
    fn moving_down_raises_the_jobs_passed_and_leaves_the_moved_one() {
        let q = queue(&[(1, 50), (2, 50), (3, 50)]);
        assert_eq!(plan_move(&q, 1, 2), Ok(changes(&[(2, 51), (3, 51)])));
    }

    #[test]
    fn a_job_already_in_place_changes_nothing() {
        let q = queue(&[(1, 50), (2, 50)]);
        assert_eq!(plan_move(&q, 2, 1), Ok(vec![]));
        assert_eq!(plan_move(&q, 2, 9), Ok(vec![]));
        assert_eq!(plan_move(&q, 7, 0), Err(Blocked::Missing));
        assert_eq!(plan_move(&[], 7, 0), Err(Blocked::Missing));
    }

    #[test]
    fn at_the_highest_priority_the_others_go_down() {
        let q = queue(&[(1, 100), (2, 50)]);
        assert_eq!(plan_move(&q, 2, 0), Ok(changes(&[(2, 100), (1, 99)])));
    }

    #[test]
    fn an_earlier_number_needs_no_higher_priority() {
        // Job 1 ties with job 2 and wins by number.
        let q = queue(&[(2, 60), (1, 50)]);
        assert_eq!(plan_move(&q, 1, 0), Ok(changes(&[(1, 60)])));
    }

    #[test]
    fn no_room_below_the_highest() {
        // Job 3 cannot beat job 1 by number, so both of the earlier jobs step down.
        let q = queue(&[(1, 100), (2, 100), (3, 1)]);
        assert_eq!(
            plan_move(&q, 3, 0),
            Ok(changes(&[(3, 100), (1, 99), (2, 99)]))
        );
    }

    /// Every move in every small queue gives the wanted order.
    #[test]
    fn every_move_gives_the_wanted_order() {
        let priorities = [1, 2, 50, 99, 100];
        let mut checked = 0;
        for a in priorities {
            for b in priorities {
                for c in priorities {
                    for d in priorities {
                        let mut q = queue(&[(4, a), (2, b), (3, c), (1, d)]);
                        q.sort_by(|x, y| queue_order((x.priority, x.id), (y.priority, y.id)));
                        for from in 0..4 {
                            for to in 0..4 {
                                let id = q[from].id;
                                let mut wanted: Vec<i32> = q.iter().map(|e| e.id).collect();
                                wanted.remove(from);
                                wanted.insert(to, id);
                                let done = plan_move(&q, id, to).unwrap();
                                let mut after = q.clone();
                                for change in done {
                                    assert!((1..=100).contains(&change.priority));
                                    after
                                        .iter_mut()
                                        .find(|e| e.id == change.id)
                                        .unwrap()
                                        .priority = change.priority;
                                }
                                after.sort_by(|x, y| {
                                    queue_order((x.priority, x.id), (y.priority, y.id))
                                });
                                let got: Vec<i32> = after.iter().map(|e| e.id).collect();
                                assert_eq!(got, wanted, "queue {q:?}, move {id} to {to}");
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(checked, 5 * 5 * 5 * 5 * 4 * 4);
    }
}
