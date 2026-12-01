//! DX-0 dependency boundaries. No transport, worker admission or media execution.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use vvf_core::Error;

/// A planner-owned task identifier, scoped to one graph/job.
pub type TaskId = u64;

/// A source region, independent of its encoded byte length or execution lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Immutable source identity inside a validated graph. Attempts and workers
/// belong to leases; neither changes where a task's result belongs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WorkAddress {
    pub stream_id: u32,
    pub shot_id: u64,
    pub frame_start: u64,
    pub frame_count: u32,
    pub spatial_region: Region,
    pub component_id: u32,
}

impl WorkAddress {
    fn validate(self) -> Result<(), Error> {
        let region = self.spatial_region;
        if self.frame_count == 0 || region.width == 0 || region.height == 0 {
            return Err(Error::Invalid("DX empty source address"));
        }
        self.frame_start
            .checked_add(u64::from(self.frame_count))
            .ok_or(Error::Limit("DX source frame range"))?;
        region
            .x
            .checked_add(region.width)
            .and_then(|_| region.y.checked_add(region.height))
            .ok_or(Error::Limit("DX source spatial range"))?;
        Ok(())
    }
}

/// Priority applies only to dependency-ready work. Canonical output positions
/// break ties; changing policy never changes the graph or output order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadyPolicy {
    #[default]
    Canonical,
    LongestFirst,
    ShortestFirst,
    LargestMemoryFirst,
}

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
    children: BTreeMap<TaskId, Vec<TaskId>>,
    addresses: BTreeMap<TaskId, WorkAddress>,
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
        Ok(Self {
            tasks: map,
            order,
            children,
            addresses: BTreeMap::new(),
        })
    }

    /// Source-addressed graph. Derives canonical positions from stream, frame,
    /// row, column and component, independent of submission order and shot IDs.
    /// The planner still validates source bounds, coverage and operation-specific
    /// overlap rules. Addresses are local metadata, not a new wire format.
    pub fn new_addressed(
        mut tasks: Vec<(TaskBoundary, WorkAddress)>,
        max_tasks: usize,
        max_edges: usize,
    ) -> Result<Self, Error> {
        if tasks.is_empty() || tasks.len() > max_tasks || tasks.len() > u32::MAX as usize {
            return Err(Error::Limit("DX task count"));
        }
        let mut unique = BTreeSet::new();
        for (_, address) in &tasks {
            address.validate()?;
            if !unique.insert((
                address.stream_id,
                address.frame_start,
                address.frame_count,
                address.spatial_region,
                address.component_id,
            )) {
                return Err(Error::Invalid("DX duplicate source address"));
            }
        }
        tasks.sort_by_key(|(_, a)| {
            (
                (a.stream_id, a.frame_start),
                (a.spatial_region.y, a.spatial_region.x),
                (a.component_id, a.frame_count),
                (a.spatial_region.width, a.spatial_region.height),
            )
        });
        let mut addresses = BTreeMap::new();
        let boundaries = tasks
            .into_iter()
            .enumerate()
            .map(|(position, (mut task, address))| {
                task.canonical_position = position as u32;
                addresses.insert(task.id, address);
                task
            })
            .collect();
        let mut graph = Self::new(boundaries, max_tasks, max_edges)?;
        graph.addresses = addresses;
        Ok(graph)
    }

    pub fn address(&self, id: TaskId) -> Option<&WorkAddress> {
        self.addresses.get(&id)
    }

    pub fn execution(&self) -> Execution<'_> {
        Execution {
            graph: self,
            complete: BTreeSet::new(),
            remaining: self
                .tasks
                .iter()
                .map(|(&id, task)| (id, task.dependencies.len()))
                .collect(),
            ready: self
                .tasks
                .values()
                .filter(|task| task.dependencies.is_empty())
                .map(|task| (task.canonical_position, task.id))
                .collect(),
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
    remaining: BTreeMap<TaskId, usize>,
    ready: BTreeSet<(u32, TaskId)>,
}

impl Execution<'_> {
    /// Ready work in canonical order. Reservation/leases belong to the runtime.
    pub fn ready(&self) -> Vec<&TaskBoundary> {
        self.ready
            .iter()
            .map(|(_, id)| &self.graph.tasks[id])
            .collect()
    }

    pub fn ready_with_policy(&self, policy: ReadyPolicy) -> Vec<&TaskBoundary> {
        let mut tasks = self.ready();
        if policy == ReadyPolicy::Canonical {
            return tasks;
        }
        tasks.sort_by(|a, b| {
            let priority = match policy {
                ReadyPolicy::Canonical => std::cmp::Ordering::Equal,
                ReadyPolicy::LongestFirst => b.compute_units.cmp(&a.compute_units),
                ReadyPolicy::ShortestFirst => a.compute_units.cmp(&b.compute_units),
                ReadyPolicy::LargestMemoryFirst => b.memory_bytes.cmp(&a.memory_bytes),
            };
            priority.then_with(|| a.canonical_position.cmp(&b.canonical_position))
        });
        tasks
    }

    pub fn is_ready(&self, id: TaskId) -> bool {
        self.graph
            .tasks
            .get(&id)
            .is_some_and(|task| self.ready.contains(&(task.canonical_position, id)))
    }

    /// Call only after operation-specific structural, fidelity and identity
    /// checks. Returns false for duplicates; rejects premature completions.
    pub fn mark_verified(&mut self, id: TaskId) -> Result<bool, Error> {
        let task = self
            .graph
            .tasks
            .get(&id)
            .ok_or(Error::Invalid("DX unknown task"))?;
        if self.complete.contains(&id) {
            return Ok(false);
        }
        if !self.is_ready(id) {
            return Err(Error::Invalid("DX incomplete prerequisites"));
        }
        self.ready.remove(&(task.canonical_position, id));
        self.complete.insert(id);
        if let Some(children) = self.graph.children.get(&id) {
            for child in children {
                let left = self
                    .remaining
                    .get_mut(child)
                    .ok_or(Error::Invalid("DX graph index"))?;
                *left -= 1;
                if *left == 0 {
                    self.ready
                        .insert((self.graph.tasks[child].canonical_position, *child));
                }
            }
        }
        Ok(true)
    }

    pub fn is_complete(&self) -> bool {
        self.complete.len() == self.graph.tasks.len()
    }
}
