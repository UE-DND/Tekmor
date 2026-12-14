use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

/// Console pane variants arranged inside the workbench split tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConsolePane {
    BuildLog,
    Serial,
    Terminal,
}

impl ConsolePane {
    /// All pane variants in canonical initial tab order.
    pub const ALL: [Self; 3] = [Self::BuildLog, Self::Serial, Self::Terminal];
}

/// Split orientation of a [`Split`] node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Target edge when splitting a pane group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    #[must_use]
    pub const fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Horizontal,
            Self::Top | Self::Bottom => Axis::Vertical,
        }
    }

    #[must_use]
    pub const fn inserts_first(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

/// Drop or menu move destination for a [`ConsolePane`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Tabs {
        group_id: Uuid,
        before: Option<ConsolePane>,
    },
    Split {
        group_id: Uuid,
        edge: Edge,
    },
}

impl Destination {
    #[must_use]
    pub const fn group_id(self) -> Uuid {
        match self {
            Self::Tabs { group_id, .. } | Self::Split { group_id, .. } => group_id,
        }
    }
}

/// Leaf tab group in the workbench binary tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: Uuid,
    pub tabs: Vec<ConsolePane>,
    pub selected: ConsolePane,
}

/// Internal split node in the workbench binary tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Split {
    pub id: Uuid,
    pub axis: Axis,
    pub fraction: f64,
    pub first: Box<Node>,
    pub second: Box<Node>,
}

/// Recursive binary tree node representing either a tab [`Group`] or a [`Split`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Node {
    Group(Group),
    Split(Split),
}

impl Node {
    #[must_use]
    pub const fn id(&self) -> Uuid {
        match self {
            Self::Group(group) => group.id,
            Self::Split(split) => split.id,
        }
    }

    #[must_use]
    pub fn groups(&self) -> Vec<&Group> {
        match self {
            Self::Group(group) => vec![group],
            Self::Split(split) => {
                let mut out = split.first.groups();
                out.extend(split.second.groups());
                out
            }
        }
    }

    #[must_use]
    pub fn visible_panes(&self) -> Vec<ConsolePane> {
        self.groups().into_iter().map(|g| g.selected).collect()
    }

    fn replace_group(&mut self, id: Uuid, replacement: &impl Fn(&Group) -> Self) {
        match self {
            Self::Group(group) if group.id == id => *self = replacement(group),
            Self::Group(_) => {}
            Self::Split(split) => {
                split.first.replace_group(id, replacement);
                split.second.replace_group(id, replacement);
            }
        }
    }

    fn removing_collapsing(&self, pane: ConsolePane) -> Option<Self> {
        match self {
            Self::Group(group) => {
                let mut next = group.clone();
                if let Some(index) = next.tabs.iter().position(|&p| p == pane) {
                    next.tabs.remove(index);
                    if next.tabs.is_empty() {
                        return None;
                    }
                    if next.selected == pane {
                        next.selected = next.tabs[index.min(next.tabs.len() - 1)];
                    }
                }
                Some(Self::Group(next))
            }
            Self::Split(split) => {
                let first = split.first.removing_collapsing(pane);
                let second = split.second.removing_collapsing(pane);
                match (first, second) {
                    (None, None) => None,
                    (None, Some(s)) => Some(s),
                    (Some(f), None) => Some(f),
                    (Some(f), Some(s)) => Some(Self::Split(Split {
                        id: split.id,
                        axis: split.axis,
                        fraction: split.fraction,
                        first: Box::new(f),
                        second: Box::new(s),
                    })),
                }
            }
        }
    }

    fn set_fraction(&mut self, fraction: f64, split_id: Uuid) {
        if let Self::Split(split) = self {
            if split.id == split_id {
                split.fraction = fraction;
            } else {
                split.first.set_fraction(fraction, split_id);
                split.second.set_fraction(fraction, split_id);
            }
        }
    }

    fn collect_ids(&self, ids: &mut HashSet<Uuid>) -> bool {
        if !ids.insert(self.id()) {
            return false;
        }
        match self {
            Self::Group(group) => group.tabs.contains(&group.selected),
            Self::Split(split) => {
                (0.0..=1.0).contains(&split.fraction)
                    && split.first.collect_ids(ids)
                    && split.second.collect_ids(ids)
            }
        }
    }
}

/// Dockable binary split-tree layout for the three console panes (`version = 1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkbenchLayout {
    pub version: u32,
    pub root: Node,
    pub active_pane: ConsolePane,
}

impl Default for WorkbenchLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkbenchLayout {
    /// Creates the default single-group layout containing all three panes.
    #[must_use]
    pub fn new() -> Self {
        Self {
            version: 1,
            root: Node::Group(Group {
                id: Uuid::new_v4(),
                tabs: ConsolePane::ALL.to_vec(),
                selected: ConsolePane::BuildLog,
            }),
            active_pane: ConsolePane::BuildLog,
        }
    }

    #[must_use]
    pub const fn is_split(&self) -> bool {
        matches!(self.root, Node::Split(_))
    }

    /// Validates all layout invariants (`version == 1`, unique IDs, all 3 panes present once).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let tabs: Vec<ConsolePane> = self
            .root
            .groups()
            .into_iter()
            .flat_map(|g| g.tabs.iter().copied())
            .collect();
        let mut ids = HashSet::new();
        self.version == 1
            && tabs.len() == ConsolePane::ALL.len()
            && ConsolePane::ALL.iter().all(|p| tabs.contains(p))
            && self.root.visible_panes().contains(&self.active_pane)
            && self.root.collect_ids(&mut ids)
    }

    pub fn select(&mut self, pane: ConsolePane, activate: bool) {
        let Some(group) = self.group_containing(pane) else {
            return;
        };
        let group_id = group.id;
        if group.selected != pane {
            self.root.replace_group(group_id, &|group| {
                let mut next = group.clone();
                next.selected = pane;
                Node::Group(next)
            });
        }
        if activate || !self.root.visible_panes().contains(&self.active_pane) {
            self.active_pane = pane;
        }
    }

    #[must_use]
    pub fn group_containing(&self, pane: ConsolePane) -> Option<&Group> {
        self.root
            .groups()
            .into_iter()
            .find(|g| g.tabs.contains(&pane))
    }

    #[must_use]
    pub fn can_move(&self, pane: ConsolePane, destination: Destination) -> bool {
        let Some(source) = self.group_containing(pane) else {
            return false;
        };
        let Some(target) = self
            .root
            .groups()
            .into_iter()
            .find(|g| g.id == destination.group_id())
        else {
            return false;
        };
        match destination {
            Destination::Split { .. } => source.id != target.id || source.tabs.len() > 1,
            Destination::Tabs { before, .. } => {
                before.is_none_or(|b| b != pane && target.tabs.contains(&b))
            }
        }
    }

    pub fn move_pane(&mut self, pane: ConsolePane, destination: Destination) -> bool {
        if !self.can_move(pane, destination) {
            return false;
        }
        let same_group = matches!(
            destination,
            Destination::Tabs { group_id, .. }
                if self.group_containing(pane).is_some_and(|g| g.id == group_id)
        );
        if !same_group {
            let Some(remaining) = self.root.removing_collapsing(pane) else {
                return false;
            };
            self.root = remaining;
        }
        self.root
            .replace_group(destination.group_id(), &|group| match destination {
                Destination::Tabs { before, .. } => {
                    let mut next = group.clone();
                    next.tabs.retain(|&p| p != pane);
                    let idx = before
                        .and_then(|b| next.tabs.iter().position(|&p| p == b))
                        .unwrap_or(next.tabs.len());
                    next.tabs.insert(idx, pane);
                    next.selected = pane;
                    Node::Group(next)
                }
                Destination::Split { edge, .. } => {
                    let new_group = Box::new(Node::Group(Group {
                        id: Uuid::new_v4(),
                        tabs: vec![pane],
                        selected: pane,
                    }));
                    let existing = Box::new(Node::Group(group.clone()));
                    let (first, second) = if edge.inserts_first() {
                        (new_group, existing)
                    } else {
                        (existing, new_group)
                    };
                    Node::Split(Split {
                        id: Uuid::new_v4(),
                        axis: edge.axis(),
                        fraction: 0.5,
                        first,
                        second,
                    })
                }
            });
        self.active_pane = pane;
        true
    }

    pub fn toggle_split(&mut self) {
        if self.is_split() {
            self.merge();
        } else if let Some(serial_group_id) =
            self.group_containing(ConsolePane::Serial).map(|g| g.id)
        {
            let pane = self.active_pane;
            self.move_pane(
                ConsolePane::Serial,
                Destination::Split {
                    group_id: serial_group_id,
                    edge: Edge::Bottom,
                },
            );
            self.select(ConsolePane::BuildLog, false);
            self.active_pane = if pane == ConsolePane::Terminal {
                ConsolePane::BuildLog
            } else {
                pane
            };
        }
    }

    pub fn merge(&mut self) {
        if !self.is_split() {
            return;
        }
        let Some(active_group_id) = self.group_containing(self.active_pane).map(|g| g.id) else {
            return;
        };
        let all_tabs: Vec<ConsolePane> = self
            .root
            .groups()
            .into_iter()
            .flat_map(|g| g.tabs.iter().copied())
            .collect();
        self.root = Node::Group(Group {
            id: active_group_id,
            tabs: all_tabs,
            selected: self.active_pane,
        });
    }

    pub fn resize(&mut self, split_id: Uuid, fraction: f64) {
        if fraction.is_finite() {
            self.root.set_fraction(fraction.clamp(0.0, 1.0), split_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_is_valid_and_splits_cleanly() {
        let mut layout = WorkbenchLayout::new();
        assert!(layout.is_valid());
        assert!(!layout.is_split());

        layout.toggle_split();
        assert!(layout.is_valid());
        assert!(layout.is_split());
        assert_eq!(layout.root.visible_panes().len(), 2);

        layout.merge();
        assert!(layout.is_valid());
        assert!(!layout.is_split());
    }

    #[test]
    fn move_into_own_split_creates_valid_tree_and_collapses_empty_group() {
        let mut layout = WorkbenchLayout::new();
        let root_id = layout.root.id();
        assert!(layout.move_pane(
            ConsolePane::Terminal,
            Destination::Split {
                group_id: root_id,
                edge: Edge::Right,
            },
        ));
        assert!(layout.is_valid());
        let term_group_id = layout.group_containing(ConsolePane::Terminal).unwrap().id;
        let main_group_id = layout.group_containing(ConsolePane::BuildLog).unwrap().id;

        assert!(layout.move_pane(
            ConsolePane::Terminal,
            Destination::Tabs {
                group_id: main_group_id,
                before: Some(ConsolePane::BuildLog),
            },
        ));
        assert!(layout.is_valid());
        assert!(!layout.is_split());
        assert_ne!(term_group_id, main_group_id);
    }
}
