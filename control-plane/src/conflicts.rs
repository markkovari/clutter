use std::collections::HashMap;

/// Tracks which files each active agent is touching.
/// Used to warn the operator when two agents overlap on the same paths.
#[derive(Debug, Default)]
pub struct ConflictTracker {
    /// agent_id -> set of file paths
    agent_files: HashMap<String, Vec<String>>,
}

impl ConflictTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register the files an agent is currently touching.
    pub fn update(&mut self, agent_id: &str, files: Vec<String>) {
        self.agent_files.insert(agent_id.to_string(), files);
    }

    /// Remove an agent (it finished or was killed).
    pub fn remove(&mut self, agent_id: &str) {
        self.agent_files.remove(agent_id);
    }

    /// Return pairs of (agent_a, agent_b, overlapping_files) for any conflicts.
    #[allow(dead_code)] // used via lib.rs in integration tests
    pub fn conflicts(&self) -> Vec<(String, String, Vec<String>)> {
        let agents: Vec<_> = self.agent_files.iter().collect();
        let mut result = Vec::new();

        for i in 0..agents.len() {
            for j in (i + 1)..agents.len() {
                let (a_id, a_files) = agents[i];
                let (b_id, b_files) = agents[j];

                let overlap: Vec<String> = a_files
                    .iter()
                    .filter(|f| b_files.contains(f))
                    .cloned()
                    .collect();

                if !overlap.is_empty() {
                    result.push((a_id.clone(), b_id.clone(), overlap));
                }
            }
        }
        result
    }

    #[allow(dead_code)] // used via lib.rs in integration tests
    pub fn is_empty(&self) -> bool {
        self.agent_files.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_conflict() {
        let mut tracker = ConflictTracker::new();
        tracker.update("agent-1", vec!["src/app.rs".into(), "Cargo.toml".into()]);
        tracker.update("agent-2", vec!["src/lib.rs".into()]);
        assert!(tracker.conflicts().is_empty());
    }

    #[test]
    fn test_conflict_detected() {
        let mut tracker = ConflictTracker::new();
        tracker.update("agent-1", vec!["src/app.rs".into(), "Cargo.toml".into()]);
        tracker.update("agent-2", vec!["src/app.rs".into(), "src/lib.rs".into()]);

        let conflicts = tracker.conflicts();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].2, vec!["src/app.rs"]);
    }

    #[test]
    fn test_remove_clears_conflicts() {
        let mut tracker = ConflictTracker::new();
        tracker.update("agent-1", vec!["src/app.rs".into()]);
        tracker.update("agent-2", vec!["src/app.rs".into()]);
        tracker.remove("agent-1");
        assert!(tracker.conflicts().is_empty());
    }
}
