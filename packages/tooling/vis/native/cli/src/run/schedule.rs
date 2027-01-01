//! The task graph of a run as the scheduler sees it: what each task waits for, what waits for it, which tasks a failure
//! keeps from starting (`#propagateFailure`), and the order a run of hits is printed in (`getNextBatch` over tasks whose
//! lookups all resolve at once).
//!
//! Tasks are named by their index in the task graph (project order, the order [`task_runner_core::TaskKeyer::tasks`]
//! lists them in).

use std::collections::{HashMap, HashSet, VecDeque};

use task_runner_core::RunTask;

/// What the tasks of a run wait for, and what waits for them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Graph {
    /// The tasks each task depends on, in the order the graph lists them; an edge listed twice is listed twice.
    dependencies: Vec<Vec<usize>>,
    /// The tasks that depend on each task, as Node builds its forward lookup: in graph order, once for each edge.
    dependents: Vec<Vec<usize>>,
}

impl Graph {
    /// The graph of `tasks`. `None` for an edge to a task the run does not hold (Node treats such an edge as already
    /// satisfied, which this module does not).
    pub(super) fn new(tasks: &[RunTask]) -> Option<Self> {
        let position: HashMap<&str, usize> =
            tasks.iter().enumerate().map(|(index, task)| (task.id.as_str(), index)).collect();
        let mut dependencies = Vec::with_capacity(tasks.len());
        let mut dependents = vec![Vec::new(); tasks.len()];

        for (index, task) in tasks.iter().enumerate() {
            let listed: Vec<usize> =
                task.dependencies.iter().map(|id| position.get(id.as_str()).copied()).collect::<Option<_>>()?;

            for &dependency in &listed {
                dependents[dependency].push(index);
            }

            dependencies.push(listed);
        }

        Some(Self { dependencies, dependents })
    }

    /// The tasks `task` depends on.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) fn dependencies(&self, task: usize) -> &[usize] {
        &self.dependencies[task]
    }

    /// Whether no task depends on another.
    pub(super) fn is_flat(&self) -> bool {
        self.dependencies.iter().all(Vec::is_empty)
    }

    /// How many times other tasks list each task as a dependency (`#calculateDependentCounts`: an edge listed twice counts
    /// twice).
    pub(super) fn dependent_counts(&self) -> Vec<usize> {
        self.dependents.iter().map(Vec::len).collect()
    }

    #[cfg_attr(not(unix), allow(dead_code))]
    /// The tasks a failure of `failed` keeps from starting, in the order Node marks them: its transitive dependents,
    /// breadth first, each once. The caller leaves out the ones that already have a result or are running.
    pub(super) fn blocked_by(&self, failed: usize) -> Vec<usize> {
        let mut seen: HashSet<usize> = HashSet::from([failed]);
        let mut queue = VecDeque::from([failed]);
        let mut blocked = Vec::new();

        while let Some(current) = queue.pop_front() {
            for &dependent in &self.dependents[current] {
                if seen.insert(dependent) {
                    blocked.push(dependent);
                    queue.push_back(dependent);
                }
            }
        }

        blocked
    }

    /// The order a run of hits prints in, and how many tasks start at first and after each end. Every lookup resolves in
    /// the order the tasks started (which is one order the tasks can end in, Node's being whichever happens), and a free
    /// slot is filled at once by the ready tasks that come first in `order` (the start order of all tasks, see
    /// [`super::depth::start_order`]).
    pub(super) fn hit_schedule(&self, order: &[usize], slots: usize) -> (Vec<usize>, Vec<usize>) {
        let mut started = vec![false; self.dependencies.len()];
        let mut ended = vec![false; self.dependencies.len()];
        let mut in_flight: VecDeque<usize> = VecDeque::new();
        let mut sequence = Vec::with_capacity(order.len());
        let mut batches = Vec::with_capacity(order.len() + 1);

        loop {
            let free = slots.saturating_sub(in_flight.len());
            let batch: Vec<usize> = order
                .iter()
                .copied()
                .filter(|&task| !started[task] && self.dependencies[task].iter().all(|&dependency| ended[dependency]))
                .take(free)
                .collect();

            for &task in &batch {
                started[task] = true;
                in_flight.push_back(task);
                sequence.push(task);
            }

            batches.push(batch.len());

            let Some(done) = in_flight.pop_front() else { break };

            ended[done] = true;
        }

        // The last round found nothing left to start: it is no batch after an end.
        batches.pop();

        (sequence, batches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, dependencies: &[&str]) -> RunTask {
        RunTask {
            id: id.to_owned(),
            project: id.to_owned(),
            target: "build".to_owned(),
            root: format!("packages/{id}"),
            command: "true".to_owned(),
            outputs: Vec::new(),
            dependencies: dependencies.iter().map(|id| (*id).to_owned()).collect(),
        }
    }

    fn graph(edges: &[(&str, &[&str])]) -> Graph {
        let tasks: Vec<RunTask> = edges.iter().map(|(id, dependencies)| task(id, dependencies)).collect();

        Graph::new(&tasks).unwrap()
    }

    #[test]
    fn a_dependency_the_run_does_not_hold_is_not_read() {
        assert_eq!(Graph::new(&[task("b", &["a"])]), None);
    }

    #[test]
    fn an_edge_listed_twice_counts_twice_among_the_dependents() {
        let graph = graph(&[("a", &[]), ("b", &["a", "a"]), ("c", &["a"])]);

        assert_eq!(graph.dependent_counts(), [3, 0, 0]);
        assert_eq!(graph.dependencies(1), [0, 0]);
        assert!(!graph.is_flat());
    }

    #[test]
    fn a_failure_blocks_its_dependents_breadth_first_each_once() {
        // a <- b <- d, a <- c <- d, and e beside them.
        let graph = graph(&[("a", &[]), ("b", &["a"]), ("c", &["a"]), ("d", &["b", "c"]), ("e", &[])]);

        assert_eq!(graph.blocked_by(0), [1, 2, 3]);
        assert_eq!(graph.blocked_by(1), [3]);
        assert!(graph.blocked_by(3).is_empty());
        assert!(graph.blocked_by(4).is_empty());
    }

    #[test]
    fn a_chain_is_printed_one_task_at_a_time() {
        let graph = graph(&[("a", &[]), ("b", &["a"]), ("c", &["b"])]);

        assert_eq!(graph.hit_schedule(&[2, 1, 0], 3), (vec![0, 1, 2], vec![1, 1, 1]));
    }

    #[test]
    fn a_diamond_starts_its_two_middle_tasks_together_after_the_first_ends() {
        let graph = graph(&[("a", &[]), ("b", &["a"]), ("c", &["a"]), ("d", &["b", "c"])]);
        // The start order: `a` has the most dependents, then `b` and `c` by id, then `d`.
        let order = [0, 1, 2, 3];

        assert_eq!(graph.hit_schedule(&order, 3), (vec![0, 1, 2, 3], vec![1, 2, 0, 1]));
    }

    #[test]
    fn independent_tasks_fill_the_slots_and_each_end_starts_the_next() {
        let graph = graph(&[("a", &[]), ("b", &[]), ("c", &[]), ("d", &[]), ("e", &[])]);

        assert_eq!(graph.hit_schedule(&[0, 1, 2, 3, 4], 3), (vec![0, 1, 2, 3, 4], vec![3, 1, 1, 0, 0]));
        assert_eq!(graph.hit_schedule(&[0, 1, 2, 3, 4], 1), (vec![0, 1, 2, 3, 4], vec![1, 1, 1, 1, 1]));
    }
}
