//! Lays out a commit graph in lanes, one row per commit.
//!
//! Commits come children first. Each lane waits for one commit; a commit takes
//! the lane that waits for it, then hands the lane to its first parent. Other
//! parents join a lane already waiting for them or start a new one. Lanes
//! never move sideways, so a lane that passes a row is a straight line.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// The lane of the commit's dot.
    pub lane: usize,
    /// Lanes that pass this row without touching the commit.
    pub through: Vec<usize>,
    /// Lanes from the row above that end at the commit: its children.
    pub into: Vec<usize>,
    /// Lanes from the commit to the row below: its parents.
    pub out: Vec<usize>,
}

impl Row {
    /// How many lanes the row draws in.
    pub fn width(&self) -> usize {
        self.through
            .iter()
            .chain(&self.into)
            .chain(&self.out)
            .copied()
            .chain([self.lane])
            .max()
            .unwrap_or_default()
            + 1
    }
}

fn free(lanes: &mut Vec<Option<String>>) -> usize {
    lanes.iter().position(Option::is_none).unwrap_or_else(|| {
        lanes.push(None);
        lanes.len() - 1
    })
}

/// One row for each commit, given as its ID and its parents' IDs.
pub fn layout<'a>(commits: impl IntoIterator<Item = (&'a str, &'a [String])>) -> Vec<Row> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::new();
    for (id, parents) in commits {
        let into: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, waiting)| waiting.as_deref() == Some(id))
            .map(|(i, _)| i)
            .collect();
        for &i in &into {
            lanes[i] = None;
        }
        let lane = into.first().copied().unwrap_or_else(|| free(&mut lanes));
        let through = lanes
            .iter()
            .enumerate()
            .filter(|(_, waiting)| waiting.is_some())
            .map(|(i, _)| i)
            .collect();
        let mut out = Vec::new();
        for (n, parent) in parents.iter().enumerate() {
            if let Some(j) = lanes.iter().position(|w| w.as_deref() == Some(parent)) {
                out.push(j);
                continue;
            }
            let j = if n == 0 && lanes[lane].is_none() {
                lane
            } else {
                free(&mut lanes)
            };
            lanes[j] = Some(parent.clone());
            out.push(j);
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        rows.push(Row {
            lane,
            through,
            into,
            out,
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(graph: &[(&str, &[&str])]) -> Vec<Row> {
        let owned: Vec<(String, Vec<String>)> = graph
            .iter()
            .map(|(id, parents)| {
                (
                    id.to_string(),
                    parents.iter().map(|p| p.to_string()).collect(),
                )
            })
            .collect();
        layout(owned.iter().map(|(id, p)| (id.as_str(), p.as_slice())))
    }

    fn row(lane: usize, through: &[usize], into: &[usize], out: &[usize]) -> Row {
        Row {
            lane,
            through: through.into(),
            into: into.into(),
            out: out.into(),
        }
    }

    #[test]
    fn straight_history_stays_in_one_lane() {
        assert_eq!(
            rows(&[("c", &["b"]), ("b", &["a"]), ("a", &[])]),
            [
                row(0, &[], &[], &[0]),
                row(0, &[], &[0], &[0]),
                row(0, &[], &[0], &[]),
            ]
        );
    }

    #[test]
    fn branches_and_merges_get_their_own_lanes() {
        // m merges f into main; f and b both come from a.
        let graph = rows(&[("m", &["b", "f"]), ("f", &["a"]), ("b", &["a"]), ("a", &[])]);
        assert_eq!(
            graph,
            [
                row(0, &[], &[], &[0, 1]),
                row(1, &[0], &[1], &[1]),
                row(0, &[1], &[0], &[1]),
                row(1, &[], &[1], &[]),
            ]
        );
        assert_eq!(graph[0].width(), 2);

        // Two branch tips that share a parent close into one lane.
        let tips = rows(&[("x", &["a"]), ("y", &["a"]), ("a", &[])]);
        assert_eq!(
            tips,
            [
                row(0, &[], &[], &[0]),
                row(1, &[0], &[], &[0]),
                row(0, &[], &[0], &[]),
            ]
        );
    }
}
