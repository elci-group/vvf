//! DX-0 dependency boundaries. No transport, worker admission or media execution.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use vvf_core::Error;

/// A planner-owned task identifier, scoped to one graph/job.
pub type TaskId = u64;

/// Structural prerequisites must describe actual data dependencies, never just
/// shot similarity. Resource estimates are planning hints, not enforced limits.
#[derive(Clone, Debug)]
pub struct TaskBoundary {
    pub id: TaskId,
    pub dependencies: Vec<TaskId>,
    pub canonical_position: u32,
    pub memory_bytes: u64,
    pub compute_units: u64,
}

/// Immutable, validated DAG. Completion is held separately by each execution.
pub struct TaskGraph {
    tasks: BTreeMap<TaskId, TaskBoundary>,
    order: Vec<TaskId>,
}

impl TaskGraph {
    /// Bounds both vertices and edges before building adjacency indexes.
    /// Positions must be unique; they need not be contiguous.
    pub fn new(
        tasks: Vec<TaskBoundary>,
        max_tasks: usize,
        max_edges: usize,
    ) -> Result<Self, Error> {
        if tasks.is_empty() || tasks.len() > max_tasks {
            return Err(Error::Limit("DX task count"));
        }
        let mut edges = 0usize;
        for task in &tasks {
            edges = edges
                .checked_add(task.dependencies.len())
                .filter(|n| *n <= max_edges)
                .ok_or(Error::Limit("DX edge count"))?;
        }
        let mut map = BTreeMap::new();
        let mut positions = BTreeSet::new();
        for task in tasks {
            if !positions.insert(task.canonical_position) || map.insert(task.id, task).is_some() {
                return Err(Error::Invalid("DX duplicate task or position"));
            }
        }
        let mut indegree = BTreeMap::new();
        let mut children: BTreeMap<TaskId, Vec<TaskId>> = BTreeMap::new();
        for task in map.values() {
            let mut unique = BTreeSet::new();
            for dependency in &task.dependencies {
                if !map.contains_key(dependency) || !unique.insert(*dependency) {
                    return Err(Error::Invalid("DX missing or duplicate dependency"));
                }
                children.entry(*dependency).or_default().push(task.id);
            }
            indegree.insert(task.id, task.dependencies.len());
        }
        let mut ready: VecDeque<_> = indegree
            .iter()
            .filter(|(_, n)| **n == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut visited = 0;
        while let Some(id) = ready.pop_front() {
            visited += 1;
            if let Some(next) = children.get(&id) {
                for child in next {
                    let count = indegree
                        .get_mut(child)
                        .ok_or(Error::Invalid("DX graph index"))?;
                    *count -= 1;
                    if *count == 0 {
                        ready.push_back(*child);
                    }
                }
            }
        }
        if visited != map.len() {
            return Err(Error::Invalid("DX dependency cycle"));
        }
        let mut order: Vec<_> = map.keys().copied().collect();
        order.sort_by_key(|id| map[id].canonical_position);
        Ok(Self { tasks: map, order })
    }

    pub fn execution(&self) -> Execution<'_> {
        Execution {
            graph: self,
            complete: BTreeSet::new(),
        }
    }

    /// Canonical output order, independent of assignment or completion order.
    pub fn canonical_order(&self) -> &[TaskId] {
        &self.order
    }
}

/// Coordinator-local dependency state. This is not a remote result verifier.
pub struct Execution<'a> {
    graph: &'a TaskGraph,
    complete: BTreeSet<TaskId>,
}

impl Execution<'_> {
    /// Ready work in canonical order. Reservation/leases belong to the runtime.
    pub fn ready(&self) -> Vec<&TaskBoundary> {
        self.graph
            .order
            .iter()
            .filter_map(|id| {
                let task = &self.graph.tasks[id];
                (!self.complete.contains(id)
                    && task
                        .dependencies
                        .iter()
                        .all(|dep| self.complete.contains(dep)))
                .then_some(task)
            })
            .collect()
    }

    /// Call only after operation-specific structural, fidelity and identity
    /// checks. Returns false for duplicates; rejects premature completions.
    pub fn mark_verified(&mut self, id: TaskId) -> Result<bool, Error> {
        let task = self
            .graph
            .tasks
            .get(&id)
            .ok_or(Error::Invalid("DX unknown task"))?;
        if !task
            .dependencies
            .iter()
            .all(|dep| self.complete.contains(dep))
        {
            return Err(Error::Invalid("DX incomplete prerequisites"));
        }
        Ok(self.complete.insert(id))
    }

    pub fn is_complete(&self) -> bool {
        self.complete.len() == self.graph.tasks.len()
    }
}
